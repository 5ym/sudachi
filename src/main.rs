use std::{
    env,
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::PathBuf,
};

use std::{error::Error, ffi::OsString};

use sudachi_core::{
    analysis::{morpheme::Morpheme, stateful_tokenizer::StatefulTokenizer, Mode},
    config::{Config, ConfigBuilder},
    dic::{dictionary::JapaneseDictionary, subset::InfoSubset, DictionaryAccess},
    prelude::{MorphemeList, MorphemeView},
    sentence_splitter::{SentenceSplitter, SplitSentences},
};

const DICT_VERSION: &str = include_str!("../sudachidict.version");
const RESOURCE_VERSION: &str = "0.7.0";
const CHAR_DEF: &[u8] = include_bytes!("../resources/char.def");
const UNK_DEF: &[u8] = include_bytes!("../resources/unk.def");
const REWRITE_DEF: &[u8] = include_bytes!("../resources/rewrite.def");
const DEFAULT_CONFIG: &[u8] = include_bytes!("../resources/sudachi.json");

#[derive(Debug)]
struct Args {
    /// Input text file (default: standard input)
    file: Option<PathBuf>,
    /// Split unit: A (short), B (middle), or C (named entity)
    mode: Mode,
    /// Path to the setting file in JSON format
    config_file: Option<PathBuf>,
    /// Path to the root directory of resources
    resource_dir: Option<PathBuf>,
    /// Output file (default: standard output)
    output: Option<PathBuf>,
    /// Print debug information
    debug: bool,
    /// Sentence splitting: yes/default, no/none, or only
    split_sentences: SentenceSplitMode,
    /// Print all fields
    all: bool,
    /// Output only surface forms
    wakati: bool,
    /// Use a dictionary at this path instead of the managed dictionary
    dict: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum SentenceSplitMode {
    #[default]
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


type AppResult<T> = Result<T, Box<dyn Error>>;

impl Default for Args {
    fn default() -> Self {
        Self {
            file: None, mode: Mode::C, config_file: None, resource_dir: None,
            output: None, debug: false, split_sentences: SentenceSplitMode::Default,
            all: false, wakati: false, dict: None,
        }
    }
}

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

fn invalid_input(message: impl Into<String>) -> Box<dyn Error> {
    Box::new(io::Error::new(io::ErrorKind::InvalidInput, message.into()))
}

fn parse_args() -> AppResult<Args> {
    let mut args = Args::default();
    let mut iter = env::args_os().skip(1);
    let mut positional_only = false;

    while let Some(raw) = iter.next() {
        if raw == OsString::from("--") {
            positional_only = true;
            continue;
        }
        let raw_string = raw.clone().into_string().ok();
        if positional_only || raw == OsString::from("-") || raw_string.as_ref().is_none_or(|value| !value.starts_with('-')) {
            if args.file.replace(PathBuf::from(raw)).is_some() {
                return Err(invalid_input("only one input file may be specified"));
            }
            continue;
        }

        let raw = raw_string.expect("option arguments are valid UTF-8");
        if raw.starts_with('-') && !raw.starts_with("--") && raw.len() > 2 {
            let short = &raw[1..];
            if short.chars().all(|c| matches!(c, 'd' | 'a' | 'w')) {
                for flag in short.chars() {
                    match flag {
                        'd' => args.debug = true,
                        'a' => args.all = true,
                        'w' => args.wakati = true,
                        _ => unreachable!(),
                    }
                }
                continue;
            }
        }
        let attached_option = raw.get(..2).filter(|option| matches!(*option, "-m" | "-r" | "-p" | "-o" | "-l"));
        let (option, inline_value) = if !raw.starts_with("--") && raw.len() > 2 {
            if let Some(option) = attached_option {
                (option, Some(OsString::from(raw[2..].strip_prefix('=').unwrap_or(&raw[2..]))))
            } else {
                (raw.as_str(), None)
            }
        } else {
            raw.split_once('=').map_or((raw.as_str(), None), |(a, b)| (a, Some(OsString::from(b))))
        };
        let mut value = |name: &str| -> AppResult<OsString> {
            inline_value.clone().or_else(|| iter.next())
                .ok_or_else(|| invalid_input(format!("{name} requires a value")))
        };
        match option {
            "-h" | "--help" => { print!("{HELP}"); std::process::exit(0); }
            "-V" | "--version" => { println!("sudachi {}", env!("CARGO_PKG_VERSION")); std::process::exit(0); }
            "-d" | "--debug" if inline_value.is_none() => args.debug = true,
            "-a" | "--all" if inline_value.is_none() => args.all = true,
            "-w" | "--wakati" if inline_value.is_none() => args.wakati = true,
            "-m" | "--mode" => {
                let v = value(option)?;
                let v = v.to_str().ok_or_else(|| invalid_input("mode must be valid UTF-8"))?;
                args.mode = v.parse().map_err(|e| invalid_input(format!("invalid mode: {e}")))?;
            }
            "-r" | "--config-file" => args.config_file = Some(PathBuf::from(value(option)?)),
            "-p" | "--resource_dir" => args.resource_dir = Some(PathBuf::from(value(option)?)),
            "-o" | "--output" => args.output = Some(PathBuf::from(value(option)?)),
            "-l" | "--dict" => args.dict = Some(PathBuf::from(value(option)?)),
            "--split-sentences" => {
                let v = value(option)?;
                let v = v.to_str().ok_or_else(|| invalid_input("split mode must be valid UTF-8"))?;
                args.split_sentences = v.parse().map_err(|e| invalid_input(format!("invalid --split-sentences value: {e}")))?;
            }
            _ => return Err(invalid_input(format!("unknown or invalid option: {option}\nTry 'sudachi --help' for usage."))),
        }
    }
    Ok(args)
}

fn cache_root() -> AppResult<PathBuf> {
    let base = if cfg!(target_os = "windows") {
        env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("AppData").join("Local").into_os_string()))
            .map(PathBuf::from)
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

fn ensure_resource(name: &str, bytes: &[u8]) -> AppResult<PathBuf> {
    let path = cache_root()?.join("resources").join(RESOURCE_VERSION).join(name);
    if !path.is_file() {
        let parent = path.parent().expect("cache path has parent");
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        match temp.persist(&path) {
            Ok(_) => {}
            Err(_e) if path.is_file() => {}
            Err(e) => return Err(e.error.into()),
        }
    }
    Ok(path)
}

fn ensure_dictionary() -> AppResult<PathBuf> {
    let version = DICT_VERSION.trim();
    if version.len() != 8 || !version.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid_input(format!("invalid bundled SudachiDict version: {version}")));
    }

    let dir = cache_root()?.join("dict").join(version);
    let dictionary = dir.join("system_core.dic");
    if dictionary.is_file() {
        if fs::metadata(&dictionary)?.len() > 0 {
            return Ok(dictionary);
        }
        fs::remove_file(&dictionary)?;
    }
    fs::create_dir_all(&dir)?;

    let url = format!("https://github.com/WorksApplications/SudachiDict/releases/download/v{version}/sudachi-dictionary-{version}-core.zip");
    eprintln!("SudachiDict {version} を初回ダウンロード中...");
    let response = ureq::get(&url).call()
        .map_err(|e| invalid_input(format!("辞書のダウンロードに失敗しました ({url}): {e}")))?;
    let mut archive_file = tempfile::NamedTempFile::new_in(&dir)?;
    io::copy(&mut response.into_body().into_reader(), &mut archive_file)?;
    let mut archive = zip::ZipArchive::new(archive_file.reopen()?)?;
    let entry_index = (0..archive.len())
        .find(|&i| archive.by_index(i).map(|f| f.name().map(|name| name.ends_with("/system_core.dic") || name == "system_core.dic").unwrap_or(false)).unwrap_or(false))
        .ok_or_else(|| invalid_input("ダウンロードした辞書ZIPに system_core.dic がありません"))?;
    let mut entry = archive.by_index(entry_index)?;
    if entry.size() == 0 {
        return Err(invalid_input("ダウンロードした system_core.dic が空です"));
    }

    let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
    io::copy(&mut entry, &mut staged)?;
    staged.as_file().sync_all()?;
    match staged.persist(&dictionary) {
        Ok(_) => {}
        Err(_e) if dictionary.is_file() && fs::metadata(&dictionary)?.len() > 0 => {}
        Err(e) => return Err(e.error.into()),
    }
    eprintln!("辞書を保存しました: {}", dictionary.display());
    Ok(dictionary)
}

fn write_morpheme<W: Write, D: DictionaryAccess>(
    writer: &mut W,
    morpheme: &Morpheme<'_, D>,
    all: bool,
) -> AppResult<()> {
    write!(writer, "{}\t", morpheme.surface())?;
    let pos = morpheme.part_of_speech();
    for (i, item) in pos.iter().enumerate() {
        if i > 0 { write!(writer, ",")?; }
        write!(writer, "{item}")?;
    }
    write!(writer, "\t{}", morpheme.normalized_form())?;
    if all {
        write!(writer, "\t{}\t{}\t{}\t{:?}",
            morpheme.dictionary_form(),
            morpheme.reading_form(),
            morpheme.dictionary_id(),
            morpheme.synonym_group_ids())?;
        if morpheme.is_oov() { write!(writer, "\t(OOV)")?; }
    }
    writeln!(writer)?;
    Ok(())
}

fn tokenize_and_write<W: Write>(
    input: &str,
    tokenizer: &mut StatefulTokenizer<&JapaneseDictionary>,
    morphemes: &mut MorphemeList<&JapaneseDictionary>,
    writer: &mut W,
    args: &Args,
) -> AppResult<()> {
    tokenizer.reset().push_str(input);
    tokenizer.do_tokenize()
        .map_err(|e| invalid_input(format!("形態素解析に失敗しました: {e}")))?;
    morphemes.collect_results(tokenizer)
        .map_err(|e| invalid_input(format!("解析結果を取得できません: {e}")))?;

    if args.wakati {
        for (i, morpheme) in morphemes.iter().enumerate() {
            if i > 0 { write!(writer, " ")?; }
            write!(writer, "{}", morpheme.surface())?;
        }
        writeln!(writer)?;
    } else {
        for morpheme in morphemes.iter() {
            write_morpheme(writer, &morpheme, args.all)?;
        }
        writeln!(writer, "EOS")?;
    }
    Ok(())
}

fn config_has_system_dict(value: &serde_json::Value) -> bool {
    value.get("systemDict").or_else(|| value.get("system")).is_some_and(|value| !value.is_null())
}

fn build_config(args: &Args, managed_dictionary: &PathBuf, has_system_dict: bool) -> AppResult<Config> {
    let mut builder = if let Some(path) = args.config_file.as_ref() {
        ConfigBuilder::from_file(path)?
    } else {
        ConfigBuilder::from_bytes(DEFAULT_CONFIG)?
    };

    let override_dict = args.dict.clone()
        .or_else(|| std::env::var_os("SUDACHI_DICT_PATH").map(PathBuf::from));
    if let Some(path) = override_dict {
        builder = builder.system_dict(path);
    } else if !has_system_dict {
        builder = builder.system_dict(managed_dictionary.clone());
    }

    let resource_dir = if let Some(path) = args.resource_dir.as_ref() {
        path.clone()
    } else {
        ensure_resource("char.def", CHAR_DEF)?;
        ensure_resource("unk.def", UNK_DEF)?;
        ensure_resource("rewrite.def", REWRITE_DEF)?;
        cache_root()?.join("resources").join(RESOURCE_VERSION)
    };
    builder = builder.prepend_resolver_root(resource_dir);
    Ok(builder.build())
}

fn run() -> AppResult<()> {
    let args = parse_args()?;

    let explicit_dict = args.dict.clone()
        .or_else(|| std::env::var_os("SUDACHI_DICT_PATH").map(PathBuf::from));
    if let Some(path) = explicit_dict.as_ref() {
        if !path.is_file() {
            return Err(invalid_input(format!("指定された辞書ファイルがありません: {}", path.display())));
        }
    }

    let has_system_dict = if explicit_dict.is_none() {
        if let Some(config_path) = args.config_file.as_ref() {
            let value: serde_json::Value = serde_json::from_reader(File::open(config_path)?)?;
            config_has_system_dict(&value)
        } else {
            false
        }
    } else {
        false
    };
    let managed_dictionary = if explicit_dict.is_some() || has_system_dict {
        explicit_dict.unwrap_or_default()
    } else {
        ensure_dictionary()?
    };

    let config = build_config(&args, &managed_dictionary, has_system_dict)?;
    let dict = JapaneseDictionary::from_cfg(&config)
        .map_err(|e| invalid_input(format!("辞書を読み込めません: {e:?}")))?;

    let input: Box<dyn Read> = match args.file.as_ref() {
        Some(path) => Box::new(File::open(path)
            .map_err(|e| invalid_input(format!("入力ファイルを開けません {}: {e}", path.display())))?),
        None => Box::new(io::stdin()),
    };
    let output: Box<dyn Write> = match args.output.as_ref() {
        Some(path) => Box::new(File::create(path)
            .map_err(|e| invalid_input(format!("出力ファイルを開けません {}: {e}", path.display())))?),
        None => Box::new(io::stdout()),
    };
    let mut reader = BufReader::new(input);
    let mut writer = BufWriter::new(output);
    let mut tokenizer = StatefulTokenizer::create(&dict, args.debug, args.mode);
    let subset = if args.all {
        InfoSubset::POS_ID | InfoSubset::NORMALIZED_FORM | InfoSubset::DICTIONARY_FORM
            | InfoSubset::READING_FORM | InfoSubset::SYNONYM_GROUP_IDS
    } else {
        InfoSubset::POS_ID | InfoSubset::NORMALIZED_FORM
    };
    tokenizer.set_subset(subset);
    let mut morphemes = MorphemeList::empty(&dict);
    let splitter = SentenceSplitter::new().with_checker(dict.lexicon());

    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 {
        let input = line.trim_end_matches(['\r', '\n']);
        match args.split_sentences {
            SentenceSplitMode::Only => {
                for (_, sentence) in splitter.split(input) {
                    writer.write_all(sentence.as_bytes())?;
                }
            }
            SentenceSplitMode::Default => {
                for (_, sentence) in splitter.split(input) {
                    tokenize_and_write(sentence, &mut tokenizer, &mut morphemes, &mut writer, &args)?;
                }
            }
            SentenceSplitMode::None => {
                tokenize_and_write(input, &mut tokenizer, &mut morphemes, &mut writer, &args)?;
            }
        }
        writer.flush()?;
        line.clear();
    }
    Ok(())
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

    #[test]
    fn null_system_dictionary_uses_managed_dictionary() {
        assert!(!config_has_system_dict(&serde_json::json!({ "systemDict": null })));
        assert!(!config_has_system_dict(&serde_json::json!({ "system": null })));
    }

    #[test]
    fn configured_system_dictionary_is_detected() {
        assert!(config_has_system_dict(&serde_json::json!({ "systemDict": "system.dic" })));
        assert!(config_has_system_dict(&serde_json::json!({ "system": "system.dic" })));
    }
}
