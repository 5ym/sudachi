use std::{
    env,
    error::Error,
    ffi::OsString,
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use sudachi_core::{
    analysis::{stateful_tokenizer::StatefulTokenizer, Mode},
    config::{Config, ConfigBuilder},
    dic::{dictionary::JapaneseDictionary, subset::InfoSubset},
    prelude::MorphemeList,
    sentence_splitter::{SentenceSplitter, SplitSentences},
};

const DICT_VERSION: &str = include_str!("../sudachidict.version");
const DICT_ENTRY: &str = "system_core.dic";
const RESOURCE_VERSION: &str = "0.7.0";
const RESOURCES: [(&str, &[u8]); 3] = [
    ("char.def", include_bytes!("../resources/char.def")),
    ("unk.def", include_bytes!("../resources/unk.def")),
    ("rewrite.def", include_bytes!("../resources/rewrite.def")),
];
const DEFAULT_CONFIG: &[u8] = include_bytes!("../resources/sudachi.json");

const HELP: &str = "Japanese morphological analyzer

Usage: sudachi [OPTIONS] [FILE]

Arguments:
  [FILE]  Input text file (default: standard input)

Options:
  -m, --mode <MODE>                 Split unit: A (short), B (middle), or C (named entity) [default: C]
  -r, --config-file <FILE>          Path to the setting file in JSON format
  -p, --resource_dir <DIR>          Path to the root directory of resources
  -o, --output <FILE>               Output file (default: standard output)
  -d, --debug                       Print debug information
      --split-sentences <MODE>      Sentence splitting: yes/default, no/none, or only [default: yes]
  -a, --all                         Print all fields
  -w, --wakati                      Output only surface forms
  -l, --dict <FILE>                 Use a dictionary at this path instead of the managed dictionary
  -h, --help                        Print help
  -V, --version                     Print version
";

type AppResult<T> = Result<T, Box<dyn Error>>;

fn invalid_input(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::new(io::ErrorKind::InvalidInput, message.into()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SentenceSplitMode {
    Default,
    None,
    Only,
}

impl std::str::FromStr for SentenceSplitMode {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "yes" | "default" => Ok(Self::Default),
            "no" | "none" => Ok(Self::None),
            "only" => Ok(Self::Only),
            _ => Err("expected yes, default, no, none, or only"),
        }
    }
}

#[derive(Debug)]
struct Args {
    file: Option<PathBuf>,
    mode: Mode,
    config_file: Option<PathBuf>,
    resource_dir: Option<PathBuf>,
    output: Option<PathBuf>,
    debug: bool,
    split_sentences: SentenceSplitMode,
    all: bool,
    wakati: bool,
    dict: Option<PathBuf>,
}

fn parse_args(raw_args: impl IntoIterator<Item = OsString>) -> AppResult<Args> {
    let mut args = Args {
        file: None,
        mode: Mode::C,
        config_file: None,
        resource_dir: None,
        output: None,
        debug: false,
        split_sentences: SentenceSplitMode::Default,
        all: false,
        wakati: false,
        dict: None,
    };
    let mut iter = raw_args.into_iter();
    let mut positional_only = false;

    while let Some(raw) = iter.next() {
        if !positional_only && raw == "--" {
            positional_only = true;
            continue;
        }
        // Plain words, "-", non-UTF-8 arguments and anything after "--" name the input file.
        let option = raw.to_str().filter(|text| !positional_only && *text != "-" && text.starts_with('-')).map(str::to_owned);
        let Some(raw) = option else {
            if args.file.replace(PathBuf::from(raw)).is_some() {
                return Err(invalid_input("only one input file may be specified"));
            }
            continue;
        };

        // Grouped boolean short flags such as -aw.
        if !raw.starts_with("--") && raw.len() > 2 && raw[1..].chars().all(|c| matches!(c, 'd' | 'a' | 'w')) {
            for flag in raw[1..].chars() {
                match flag {
                    'd' => args.debug = true,
                    'a' => args.all = true,
                    _ => args.wakati = true,
                }
            }
            continue;
        }
        // Values may be attached (-mC, -m=C, --mode=C) or given as the next argument.
        let (option, inline_value) = if !raw.starts_with("--") && raw.len() > 2 {
            match raw.get(..2).filter(|option| matches!(*option, "-m" | "-r" | "-p" | "-o" | "-l")) {
                Some(option) => (option, Some(OsString::from(raw[2..].strip_prefix('=').unwrap_or(&raw[2..])))),
                None => (raw.as_str(), None),
            }
        } else {
            raw.split_once('=').map_or((raw.as_str(), None), |(a, b)| (a, Some(OsString::from(b))))
        };
        let has_value = inline_value.is_some();
        let mut value = || -> AppResult<OsString> {
            inline_value.clone().or_else(|| iter.next()).ok_or_else(|| invalid_input(format!("{option} requires a value")))
        };
        let utf8 = |value: OsString, what: &str| value.into_string().map_err(|_| invalid_input(format!("{what} must be valid UTF-8")));
        match option {
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("sudachi {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "-d" | "--debug" if !has_value => args.debug = true,
            "-a" | "--all" if !has_value => args.all = true,
            "-w" | "--wakati" if !has_value => args.wakati = true,
            "-m" | "--mode" => {
                args.mode = utf8(value()?, "mode")?.parse().map_err(|e| invalid_input(format!("invalid mode: {e}")))?;
            }
            "--split-sentences" => {
                args.split_sentences = utf8(value()?, "split mode")?
                    .parse()
                    .map_err(|e| invalid_input(format!("invalid --split-sentences value: {e}")))?;
            }
            "-r" | "--config-file" => args.config_file = Some(value()?.into()),
            "-p" | "--resource_dir" => args.resource_dir = Some(value()?.into()),
            "-o" | "--output" => args.output = Some(value()?.into()),
            "-l" | "--dict" => args.dict = Some(value()?.into()),
            _ => return Err(invalid_input(format!("unknown or invalid option: {option}\nTry 'sudachi --help' for usage."))),
        }
    }
    Ok(args)
}

fn cache_root() -> AppResult<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("AppData").join("Local")))
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Library").join("Caches"))
    } else {
        env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
    }
    .ok_or_else(|| invalid_input("cannot determine cache directory"))?;
    Ok(base.join("sudachi"))
}

fn is_nonempty_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// Writes `path` through a process-unique staging file and a rename, so readers never see a partial file.
/// Losing a race to another process that created the same file is not an error.
fn write_atomic(path: &Path, fill: impl FnOnce(&mut File) -> AppResult<()>) -> AppResult<()> {
    let staged = path.with_extension(format!("{}.tmp", std::process::id()));
    let result: AppResult<()> = File::create(&staged).map_err(Into::into).and_then(|mut file| {
        fill(&mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staged, path).map_err(Into::into)
    });
    if result.is_err() {
        let _ = fs::remove_file(&staged);
        if is_nonempty_file(path) {
            return Ok(());
        }
    }
    result
}

fn ensure_resources() -> AppResult<PathBuf> {
    let dir = cache_root()?.join("resources").join(RESOURCE_VERSION);
    for (name, bytes) in RESOURCES {
        let path = dir.join(name);
        if !path.is_file() {
            fs::create_dir_all(&dir)?;
            write_atomic(&path, |file| Ok(file.write_all(bytes)?))?;
        }
    }
    Ok(dir)
}

fn ensure_dictionary() -> AppResult<PathBuf> {
    let version = DICT_VERSION.trim();
    if version.len() != 8 || !version.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid_input(format!("invalid bundled SudachiDict version: {version}")));
    }
    let dir = cache_root()?.join("dict").join(version);
    let dictionary = dir.join(DICT_ENTRY);
    if is_nonempty_file(&dictionary) {
        return Ok(dictionary);
    }
    fs::create_dir_all(&dir)?;

    let url = format!("https://github.com/WorksApplications/SudachiDict/releases/download/v{version}/sudachi-dictionary-{version}-core.zip");
    eprintln!("SudachiDict {version} を初回ダウンロード中...");
    let response = ureq::get(&url)
        .call()
        .map_err(|e| invalid_input(format!("辞書のダウンロードに失敗しました ({url}): {e}")))?;
    let archive_path = dir.join(format!("download.{}.zip", std::process::id()));
    let result: AppResult<()> = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&archive_path)
        .map_err(Into::into)
        .and_then(|mut archive| {
            io::copy(&mut response.into_body().into_reader(), &mut archive)?;
            write_atomic(&dictionary, |out| extract_zip_entry(&mut archive, DICT_ENTRY, out))
        });
    let _ = fs::remove_file(&archive_path);
    result?;
    eprintln!("辞書を保存しました: {}", dictionary.display());
    Ok(dictionary)
}

fn le16(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]).into()
}

fn le32(bytes: &[u8], at: usize) -> u64 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]).into()
}

/// CRC-32 (IEEE) as used by ZIP, updated incrementally.
struct Crc32Writer<W> {
    inner: W,
    table: [u32; 256],
    crc: u32,
}

impl<W: Write> Crc32Writer<W> {
    fn new(inner: W) -> Self {
        let mut table = [0; 256];
        for (i, entry) in table.iter_mut().enumerate() {
            *entry = (0..8).fold(i as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 });
        }
        Self { inner, table, crc: !0 }
    }

    fn value(&self) -> u64 {
        (!self.crc).into()
    }
}

impl<W: Write> Write for Crc32Writer<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        for &byte in &buf[..written] {
            self.crc = self.table[((self.crc ^ u32::from(byte)) & 0xFF) as usize] ^ (self.crc >> 8);
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Copies the first ZIP entry named `name` (at any depth) to `out`, checking its size and CRC-32.
/// Supports stored and deflated entries without ZIP64, which covers SudachiDict archives.
fn extract_zip_entry(archive: &mut File, name: &str, out: &mut File) -> AppResult<()> {
    let bad = |what: &str| invalid_input(format!("辞書 ZIP を読めません: {what}"));

    // End of central directory record: 22 bytes plus a comment of up to 64 KiB.
    let archive_len = archive.metadata()?.len();
    let tail_len = archive_len.min(22 + 0xFFFF);
    archive.seek(SeekFrom::End(-(tail_len as i64)))?;
    let mut tail = vec![0; tail_len as usize];
    archive.read_exact(&mut tail)?;
    let eocd = tail.windows(4).rposition(|w| w == b"PK\x05\x06").filter(|&at| tail.len() - at >= 22).ok_or_else(|| bad("終端レコードがありません"))?;
    let (cd_size, cd_offset) = (le32(&tail, eocd + 12), le32(&tail, eocd + 16));
    if cd_offset == 0xFFFF_FFFF {
        return Err(bad("ZIP64 には対応していません"));
    }
    if cd_offset + cd_size > archive_len - tail_len + eocd as u64 {
        return Err(bad("中央ディレクトリの位置が壊れています"));
    }

    let mut cd = vec![0; cd_size as usize];
    archive.seek(SeekFrom::Start(cd_offset))?;
    archive.read_exact(&mut cd)?;
    let mut at = 0;
    while at + 46 <= cd.len() && cd[at..at + 4] == *b"PK\x01\x02" {
        let (method, crc, packed, size) = (le16(&cd, at + 10), le32(&cd, at + 16), le32(&cd, at + 20), le32(&cd, at + 24));
        let name_end = at + 46 + le16(&cd, at + 28);
        let entry_name = cd.get(at + 46..name_end).ok_or_else(|| bad("中央ディレクトリが壊れています"))?;
        let local_offset = le32(&cd, at + 42);
        at = name_end + le16(&cd, at + 30) + le16(&cd, at + 32);
        if !(entry_name == name.as_bytes() || entry_name.ends_with(format!("/{name}").as_bytes())) {
            continue;
        }
        if size == 0 {
            return Err(invalid_input(format!("ダウンロードした {name} が空です")));
        }
        if [packed, size, local_offset].contains(&0xFFFF_FFFF) {
            return Err(bad("ZIP64 には対応していません"));
        }

        let mut local = [0; 30];
        archive.seek(SeekFrom::Start(local_offset))?;
        archive.read_exact(&mut local)?;
        if local[..4] != *b"PK\x03\x04" {
            return Err(bad("ローカルヘッダーが壊れています"));
        }
        archive.seek(SeekFrom::Current((le16(&local, 26) + le16(&local, 28)) as i64))?;
        let mut data = Read::by_ref(archive).take(packed);
        let mut checked = Crc32Writer::new(out);
        let copied = match method {
            0 => io::copy(&mut data, &mut checked)?,
            8 => io::copy(&mut flate2::read::DeflateDecoder::new(data), &mut checked)?,
            _ => return Err(bad(&format!("圧縮方式 {method} には対応していません"))),
        };
        if copied != size || checked.value() != crc {
            return Err(bad("展開した内容のサイズか CRC が合いません"));
        }
        return Ok(());
    }
    Err(invalid_input(format!("ダウンロードした辞書 ZIP に {name} がありません")))
}

fn build_config(args: &Args) -> AppResult<Config> {
    let builder = match args.config_file.as_ref() {
        Some(path) => ConfigBuilder::from_file(path)?,
        None => ConfigBuilder::from_bytes(DEFAULT_CONFIG)?,
    };
    let resource_dir = match args.resource_dir.clone() {
        Some(path) => path,
        None => ensure_resources()?,
    };
    let mut config = builder.prepend_resolver_root(resource_dir).build();

    let explicit_dict = args.dict.clone().or_else(|| env::var_os("SUDACHI_DICT_PATH").map(PathBuf::from));
    if let Some(path) = explicit_dict {
        if !path.is_file() {
            return Err(invalid_input(format!("指定された辞書ファイルがありません: {}", path.display())));
        }
        config.system_dict = Some(path);
    } else if args.config_file.is_none() || config.system_dict.is_none() {
        // The bundled config's systemDict is a placeholder; a user config without one also gets the managed dictionary.
        config.system_dict = Some(ensure_dictionary()?);
    }
    Ok(config)
}

fn write_morphemes<W: Write>(writer: &mut W, morphemes: &MorphemeList<&JapaneseDictionary>, args: &Args) -> io::Result<()> {
    if args.wakati {
        for (i, morpheme) in morphemes.iter().enumerate() {
            if i > 0 {
                writer.write_all(b" ")?;
            }
            writer.write_all(morpheme.surface().as_bytes())?;
        }
        return writer.write_all(b"\n");
    }
    for morpheme in morphemes.iter() {
        write!(writer, "{}\t{}\t{}", morpheme.surface(), morpheme.part_of_speech().join(","), morpheme.normalized_form())?;
        if args.all {
            write!(
                writer,
                "\t{}\t{}\t{}\t{:?}\t{}",
                morpheme.dictionary_form(),
                morpheme.reading_form(),
                morpheme.dictionary_id(),
                morpheme.synonym_group_ids(),
                if morpheme.is_oov() { "(OOV)" } else { "" },
            )?;
        }
        writer.write_all(b"\n")?;
    }
    writer.write_all(b"EOS\n")
}

fn run() -> AppResult<()> {
    let args = parse_args(env::args_os().skip(1))?;
    let config = build_config(&args)?;
    let dict = JapaneseDictionary::from_cfg(&config).map_err(|e| invalid_input(format!("辞書を読み込めません: {e:?}")))?;

    let input: Box<dyn Read> = match args.file.as_ref() {
        Some(path) => Box::new(File::open(path).map_err(|e| invalid_input(format!("入力ファイルを開けません {}: {e}", path.display())))?),
        None => Box::new(io::stdin()),
    };
    let output: Box<dyn Write> = match args.output.as_ref() {
        Some(path) => Box::new(File::create(path).map_err(|e| invalid_input(format!("出力ファイルを開けません {}: {e}", path.display())))?),
        None => Box::new(io::stdout()),
    };
    let mut reader = BufReader::new(input);
    let mut writer = BufWriter::new(output);
    let mut tokenizer = StatefulTokenizer::create(&dict, args.debug, args.mode);
    tokenizer.set_subset(match (args.wakati, args.all) {
        (true, _) => InfoSubset::empty(),
        (false, false) => InfoSubset::POS_ID | InfoSubset::NORMALIZED_FORM,
        (false, true) => {
            InfoSubset::POS_ID | InfoSubset::NORMALIZED_FORM | InfoSubset::DICTIONARY_FORM | InfoSubset::READING_FORM | InfoSubset::SYNONYM_GROUP_IDS
        }
    });
    let mut morphemes = MorphemeList::empty(&dict);
    let splitter = SentenceSplitter::new().with_checker(dict.lexicon());
    let mut analyze = |text: &str, writer: &mut BufWriter<Box<dyn Write>>| -> AppResult<()> {
        tokenizer.reset().push_str(text);
        tokenizer.do_tokenize().map_err(|e| invalid_input(format!("形態素解析に失敗しました: {e}")))?;
        morphemes.collect_results(&mut tokenizer).map_err(|e| invalid_input(format!("解析結果を取得できません: {e}")))?;
        Ok(write_morphemes(writer, &morphemes, &args)?)
    };

    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 {
        let text = line.trim_end_matches(['\r', '\n']);
        match args.split_sentences {
            // Like upstream, sentences are written back to back without separators.
            SentenceSplitMode::Only => {
                for (_, sentence) in splitter.split(text) {
                    writer.write_all(sentence.as_bytes())?;
                }
            }
            SentenceSplitMode::Default => {
                for (_, sentence) in splitter.split(text) {
                    analyze(sentence, &mut writer)?;
                }
            }
            SentenceSplitMode::None => analyze(text, &mut writer)?,
        }
        if args.output.is_none() {
            writer.flush()?;
        }
        line.clear();
    }
    Ok(writer.flush()?)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("sudachi: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system_dict(json: &str) -> Option<PathBuf> {
        ConfigBuilder::from_bytes(json.as_bytes()).unwrap().build().system_dict
    }

    #[test]
    fn config_system_dictionary_detection() {
        assert_eq!(system_dict(r#"{ "systemDict": null }"#), None);
        assert_eq!(system_dict(r#"{ "system": null }"#), None);
        assert_eq!(system_dict(r#"{ "systemDict": "system.dic" }"#), Some("system.dic".into()));
        assert_eq!(system_dict(r#"{ "system": "system.dic" }"#), Some("system.dic".into()));
    }

    fn parse(list: &[&str]) -> Args {
        parse_args(list.iter().map(OsString::from)).unwrap()
    }

    #[test]
    fn options_and_input_file() {
        let args = parse(&["-mA", "-aw", "--split-sentences=only", "-o", "out.txt", "--dict=x.dic", "--", "-in.txt"]);
        assert_eq!(args.mode, Mode::A);
        assert!(args.all && args.wakati && !args.debug);
        assert_eq!(args.split_sentences, SentenceSplitMode::Only);
        assert_eq!(args.output, Some("out.txt".into()));
        assert_eq!(args.dict, Some("x.dic".into()));
        assert_eq!(args.file, Some("-in.txt".into()));
        assert_eq!(parse(&["-m=B", "in.txt"]).mode, Mode::B);
        assert!(parse_args(["a.txt", "b.txt"].map(OsString::from)).is_err());
        assert!(parse_args(["--wakati=yes"].map(OsString::from)).is_err());
        assert!(parse_args(["-m"].map(OsString::from)).is_err());
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut writer = Crc32Writer::new(io::sink());
        writer.write_all(bytes).unwrap();
        writer.value() as u32
    }

    /// Builds a one-entry ZIP the way common tools lay it out.
    fn zip_with(name: &str, method: u16, data: &[u8], size: u32, crc: u32) -> Vec<u8> {
        let mut fields = Vec::new();
        fields.extend_from_slice(&method.to_le_bytes());
        fields.extend_from_slice(&[0; 4]);
        fields.extend_from_slice(&crc.to_le_bytes());
        fields.extend_from_slice(&(data.len() as u32).to_le_bytes());
        fields.extend_from_slice(&size.to_le_bytes());
        fields.extend_from_slice(&(name.len() as u16).to_le_bytes());

        let mut zip = b"PK\x03\x04\x14\x00\x00\x00".to_vec();
        zip.extend_from_slice(&fields);
        zip.extend_from_slice(&[0; 2]);
        zip.extend_from_slice(name.as_bytes());
        zip.extend_from_slice(data);
        let cd_offset = zip.len() as u32;
        zip.extend_from_slice(b"PK\x01\x02\x14\x00\x14\x00\x00\x00");
        zip.extend_from_slice(&fields);
        zip.extend_from_slice(&[0; 12]);
        zip.extend_from_slice(&0u32.to_le_bytes());
        zip.extend_from_slice(name.as_bytes());
        let cd_size = zip.len() as u32 - cd_offset;
        zip.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00");
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&[0; 2]);
        zip
    }

    fn extract(zip: &[u8]) -> AppResult<Vec<u8>> {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sudachi-test-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir)?;
        let (archive_path, out_path) = (dir.join("a.zip"), dir.join("out"));
        fs::write(&archive_path, zip)?;
        let result = extract_zip_entry(&mut File::open(&archive_path)?, DICT_ENTRY, &mut File::create(&out_path)?).and_then(|_| Ok(fs::read(&out_path)?));
        let _ = fs::remove_dir_all(&dir);
        result
    }

    #[test]
    fn crc32_matches_reference() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn extracts_stored_and_deflated_entries() {
        let body = b"dictionary bytes dictionary bytes dictionary bytes";
        let (len, crc) = (body.len() as u32, crc32(body));
        assert_eq!(extract(&zip_with("sudachi-dictionary-20261015/system_core.dic", 0, body, len, crc)).unwrap(), body);

        let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(body).unwrap();
        assert_eq!(extract(&zip_with("system_core.dic", 8, &encoder.finish().unwrap(), len, crc)).unwrap(), body);
    }

    #[test]
    fn rejects_bad_entries() {
        let body = b"dictionary bytes";
        let (len, crc) = (body.len() as u32, crc32(body));
        assert!(extract(&zip_with("dir/system_full.dic", 0, body, len, crc)).is_err());
        assert!(extract(&zip_with("system_core.dic", 0, body, len + 1, crc)).is_err());
        assert!(extract(&zip_with("system_core.dic", 0, body, len, crc ^ 1)).is_err());
        assert!(extract(&zip_with("system_core.dic", 12, body, len, crc)).is_err());
        assert!(extract(&zip_with("system_core.dic", 0, b"", 0, 0)).is_err());
        assert!(extract(b"not a zip").is_err());

        // Lengths that run past the central directory must fail cleanly, not panic.
        for (field, name) in [(28, "system_core.dic"), (30, "other.dic")] {
            let mut broken = zip_with(name, 0, body, len, crc);
            let cd = broken.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
            broken[cd + field..cd + field + 2].copy_from_slice(&0xFFFFu16.to_le_bytes());
            assert!(extract(&broken).is_err());
        }
        // So must a central directory that claims to extend past the end record.
        let mut broken = zip_with("system_core.dic", 0, body, len, crc);
        let eocd = broken.len() - 22;
        broken[eocd + 12..eocd + 16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(extract(&broken).is_err());
    }
}
