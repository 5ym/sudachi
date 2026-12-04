use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, Write},
    path::PathBuf,
};

use clap::Parser;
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

#[derive(Parser, Debug)]
#[command(name = "sudachi", version, about = "Japanese morphological analyzer")]
struct Args {
    /// Input text file (default: standard input)
    file: Option<PathBuf>,
    /// Split unit: A (short), B (middle), or C (named entity)
    #[arg(short = 'm', long = "mode", default_value = "C")]
    mode: Mode,
    /// Path to the setting file in JSON format
    #[arg(short = 'r', long = "config-file")]
    config_file: Option<PathBuf>,
    /// Path to the root directory of resources
    #[arg(short = 'p', long = "resource_dir")]
    resource_dir: Option<PathBuf>,
    /// Output file (default: standard output)
    #[arg(short = 'o', long = "output")]
    output: Option<PathBuf>,
    /// Print debug information
    #[arg(short = 'd', long = "debug")]
    debug: bool,
    /// Sentence splitting: yes/default, no/none, or only
    #[arg(long = "split-sentences", default_value = "yes")]
    split_sentences: SentenceSplitMode,
    /// Print all fields
    #[arg(short = 'a', long = "all")]
    all: bool,
    /// Output only surface forms
    #[arg(short = 'w', long = "wakati")]
    wakati: bool,
    /// Use a dictionary at this path instead of the managed dictionary
    #[arg(short = 'l', long = "dict")]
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

fn cache_root() -> anyhow::Result<PathBuf> {
    let base = dirs::cache_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| anyhow::anyhow!("cannot determine cache directory"))?;
    Ok(base.join("sudachi"))
}

fn ensure_resource(name: &str, bytes: &[u8]) -> anyhow::Result<PathBuf> {
    let path = cache_root()?.join("resources").join(RESOURCE_VERSION).join(name);
    if !path.is_file() {
        let parent = path.parent().expect("cache path has parent");
        fs::create_dir_all(parent)?;
        let temp = parent.join(format!("{name}.tmp.{}", std::process::id()));
        fs::write(&temp, bytes)?;
        match fs::rename(&temp, &path) {
            Ok(()) => {}
            Err(_e) if path.is_file() => { let _ = fs::remove_file(temp); }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}

fn ensure_dictionary() -> anyhow::Result<PathBuf> {
    let version = DICT_VERSION.trim();
    if version.len() != 8 || !version.bytes().all(|b| b.is_ascii_digit()) {
        anyhow::bail!("invalid bundled SudachiDict version: {version}");
    }

    let dir = cache_root()?.join("dict").join(version);
    let dictionary = dir.join("system_core.dic");
    if dictionary.is_file() && fs::metadata(&dictionary)?.len() > 0 {
        return Ok(dictionary);
    }
    fs::create_dir_all(&dir)?;

    let url = format!("https://github.com/WorksApplications/SudachiDict/releases/download/v{version}/sudachi-dictionary-{version}-core.zip");
    eprintln!("SudachiDict {version} を初回ダウンロード中...");
    let response = ureq::get(&url).call()
        .map_err(|e| anyhow::anyhow!("辞書のダウンロードに失敗しました ({url}): {e}"))?;
    let mut archive_file = tempfile::NamedTempFile::new_in(&dir)?;
    let (_, body) = response.into_parts();
    let mut reader = body.into_reader();
    io::copy(&mut reader, &mut archive_file)?;
    archive_file.as_file_mut().seek(io::SeekFrom::Start(0))?;

    let mut archive = zip::ZipArchive::new(archive_file.reopen()?)?;
    let entry_index = (0..archive.len())
        .find(|&i| archive.by_index(i).map(|f| f.name().map(|name| name.ends_with("/system_core.dic") || name == "system_core.dic").unwrap_or(false)).unwrap_or(false))
        .ok_or_else(|| anyhow::anyhow!("ダウンロードした辞書ZIPに system_core.dic がありません"))?;
    let mut entry = archive.by_index(entry_index)?;
    if entry.size() == 0 {
        anyhow::bail!("ダウンロードした system_core.dic が空です");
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
) -> anyhow::Result<()> {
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
) -> anyhow::Result<()> {
    tokenizer.reset().push_str(input);
    tokenizer.do_tokenize()
        .map_err(|e| anyhow::anyhow!("形態素解析に失敗しました: {e}"))?;
    morphemes.collect_results(tokenizer)
        .map_err(|e| anyhow::anyhow!("解析結果を取得できません: {e}"))?;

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

fn build_config(args: &Args, managed_dictionary: &PathBuf) -> anyhow::Result<Config> {
    let (mut builder, has_system_dict) = if let Some(path) = args.config_file.as_ref() {
        let value: serde_json::Value = serde_json::from_reader(File::open(path)?)?;
        let has_dict = args.config_file.is_some() && value.get("systemDict").or_else(|| value.get("system")).is_some();
        (ConfigBuilder::from_file(path)?, has_dict)
    } else {
        (ConfigBuilder::from_bytes(DEFAULT_CONFIG)?, false)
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

fn run() -> anyhow::Result<()> {
    let args = Args::parse();

    let explicit_dict = args.dict.clone()
        .or_else(|| std::env::var_os("SUDACHI_DICT_PATH").map(PathBuf::from));
    let managed_dictionary = if let Some(path) = explicit_dict.as_ref() {
        if !path.is_file() {
            anyhow::bail!("指定された辞書ファイルがありません: {}", path.display());
        }
        path.clone()
    } else if let Some(config_path) = args.config_file.as_ref() {
        let value: serde_json::Value = serde_json::from_reader(File::open(config_path)?)?;
        if value.get("systemDict").or_else(|| value.get("system")).is_some() {
            PathBuf::new()
        } else {
            ensure_dictionary()?
        }
    } else {
        ensure_dictionary()?
    };

    let config = build_config(&args, &managed_dictionary)?;
    let dict = JapaneseDictionary::from_cfg(&config)
        .map_err(|e| anyhow::anyhow!("辞書を読み込めません: {e:?}"))?;

    let input: Box<dyn Read> = match args.file.as_ref() {
        Some(path) => Box::new(File::open(path)
            .map_err(|e| anyhow::anyhow!("入力ファイルを開けません {}: {e}", path.display()))?),
        None => Box::new(io::stdin()),
    };
    let output: Box<dyn Write> = match args.output.as_ref() {
        Some(path) => Box::new(File::create(path)
            .map_err(|e| anyhow::anyhow!("出力ファイルを開けません {}: {e}", path.display()))?),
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
        eprintln!("sudachi: {error:#}");
        std::process::exit(1);
    }
}
