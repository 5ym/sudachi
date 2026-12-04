use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, Write},
    path::PathBuf,
};

use clap::Parser;
use sudachi_core::{
    analysis::{morpheme::Morpheme, stateful_tokenizer::StatefulTokenizer, stateless_tokenizer::DictionaryAccess, Mode},
    config::Config,
    dic::dictionary::JapaneseDictionary,
    prelude::MorphemeList,
};

const DICT_VERSION: &str = include_str!("../sudachidict.version");
const CHAR_DEF: &[u8] = include_bytes!("../resources/char.def");
const UNK_DEF: &[u8] = include_bytes!("../resources/unk.def");
const DICT_BASE_URL: &str = "https://d2ej7fkh96fzlu.cloudfront.net/sudachidict";

#[derive(Parser, Debug)]
#[command(name = "sudachi", version, about = "Japanese morphological analyzer")]
struct Args {
    /// Input text file (default: standard input)
    file: Option<PathBuf>,
    /// Split unit: A (short), B (middle), or C (named entity)
    #[arg(short = 'm', long = "mode", default_value = "C")]
    mode: Mode,
    /// Output file (default: standard output)
    #[arg(short = 'o', long = "output")]
    output: Option<PathBuf>,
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

fn cache_root() -> anyhow::Result<PathBuf> {
    let base = dirs::cache_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| anyhow::anyhow!("cannot determine cache directory"))?;
    Ok(base.join("sudachi"))
}

fn ensure_resource(name: &str, bytes: &[u8]) -> anyhow::Result<PathBuf> {
    let path = cache_root()?.join("resources").join(name);
    if !path.is_file() {
        let parent = path.parent().expect("cache path has parent");
        fs::create_dir_all(parent)?;
        let temp = parent.join(format!("char.def.tmp.{}", std::process::id()));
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

    let url = format!("{DICT_BASE_URL}/sudachi-dictionary-{version}-core.zip");
    eprintln!("SudachiDict {version} を初回ダウンロード中...");
    let response = ureq::get(&url).call()
        .map_err(|e| anyhow::anyhow!("辞書のダウンロードに失敗しました ({url}): {e}"))?;
    let mut archive_file = tempfile::NamedTempFile::new_in(&dir)?;
    io::copy(&mut response.into_reader(), &mut archive_file)?;
    archive_file.as_file_mut().seek(io::SeekFrom::Start(0))?;

    let mut archive = zip::ZipArchive::new(archive_file.reopen()?)?;
    let entry_index = (0..archive.len())
        .find(|&i| archive.by_index(i).map(|f| f.name().ends_with("/system_core.dic") || f.name() == "system_core.dic").unwrap_or(false))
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
        Err(e) if dictionary.is_file() && fs::metadata(&dictionary)?.len() > 0 => {}
        Err(e) => return Err(e.error.into()),
    }
    eprintln!("辞書を保存しました: {}", dictionary.display());
    Ok(dictionary)
}

fn write_morpheme<W: Write, D: DictionaryAccess>(
    writer: &mut W,
    morpheme: &Morpheme<D>,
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

fn run() -> anyhow::Result<()> {
    let args = Args::parse();

    // Explicit --dict takes precedence; the environment variable is a Docker-friendly override.
    let dictionary_path = match args.dict.or_else(|| std::env::var_os("SUDACHI_DICT_PATH").map(PathBuf::from)) {
        Some(path) => {
            if !path.is_file() {
                anyhow::bail!("指定された辞書ファイルがありません: {}", path.display());
            }
            path
        }
        None => ensure_dictionary()?,
    };
    let char_def = match std::env::var_os("SUDACHI_CHAR_DEF_PATH") {
        Some(path) => {
            let path = PathBuf::from(path);
            if !path.is_file() {
                anyhow::bail!("SUDACHI_CHAR_DEF_PATH does not point to a file: {}", path.display());
            }
            path
        }
        None => ensure_resource("char.def", CHAR_DEF)?,
    };
    let unk_def = ensure_resource("unk.def", UNK_DEF)?;

    // Sudachi.rs ships these standard plugins as built-ins; configure them directly
    // so the installed executable does not depend on external plugin shared libraries.
    let mut config = Config::default();
    config.system_dict = Some(dictionary_path);
    config.character_definition_file = char_def.clone();
    config.input_text_plugins = vec![
        serde_json::json!({"class": "com.worksap.nlp.sudachi.DefaultInputTextPlugin"}),
        serde_json::json!({
            "class": "com.worksap.nlp.sudachi.ProlongedSoundMarkPlugin",
            "prolongedSoundMarks": ["ー", "-", "⁓", "〜", "〰"],
            "replacementSymbol": "ー"
        }),
        serde_json::json!({
            "class": "com.worksap.nlp.sudachi.IgnoreYomiganaPlugin",
            "leftBrackets": ["(", "（"],
            "rightBrackets": [")", "）"],
            "maxYomiganaLength": 4
        }),
    ];
    config.oov_provider_plugins = vec![
        serde_json::json!({
            "class": "com.worksap.nlp.sudachi.MeCabOovPlugin",
            "charDef": char_def,
            "unkDef": unk_def
        }),
        serde_json::json!({
            "class": "com.worksap.nlp.sudachi.SimpleOovPlugin",
            "oovPOS": ["補助記号", "一般", "*", "*", "*", "*"],
            "leftId": 5968,
            "rightId": 5968,
            "cost": 3857
        }),
    ];
    config.path_rewrite_plugins = vec![
        serde_json::json!({
            "class": "com.worksap.nlp.sudachi.JoinNumericPlugin",
            "enableNormalize": true
        }),
        serde_json::json!({
            "class": "com.worksap.nlp.sudachi.JoinKatakanaOovPlugin",
            "oovPOS": ["名詞", "普通名詞", "一般", "*", "*", "*"],
            "minLength": 3
        }),
    ];
    let dict = JapaneseDictionary::from_cfg(&config)
        .map_err(|e| anyhow::anyhow!("辞書を読み込めません: {e:?}"))?;

    let input: Box<dyn Read> = match args.file {
        Some(path) => Box::new(File::open(&path)
            .map_err(|e| anyhow::anyhow!("入力ファイルを開けません {}: {e}", path.display()))?),
        None => Box::new(io::stdin()),
    };
    let output: Box<dyn Write> = match args.output {
        Some(path) => Box::new(File::create(&path)
            .map_err(|e| anyhow::anyhow!("出力ファイルを開けません {}: {e}", path.display()))?),
        None => Box::new(io::stdout()),
    };
    let mut reader = BufReader::new(input);
    let mut writer = BufWriter::new(output);
    let mut tokenizer = StatefulTokenizer::create(&dict, false, args.mode);
    let mut morphemes = MorphemeList::empty(&dict);

    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 {
        let input = line.trim_end_matches(['\\r', '\\n']);
        tokenizer.reset().push_str(input);
        tokenizer.do_tokenize()
            .map_err(|e| anyhow::anyhow!("形態素解析に失敗しました: {e}"))?;
        morphemes.collect_results(&mut tokenizer)
            .map_err(|e| anyhow::anyhow!("解析結果を取得できません: {e}"))?;

        if args.wakati {
            for (i, morpheme) in morphemes.iter().enumerate() {
                if i > 0 { write!(writer, " ")?; }
                write!(writer, "{}", morpheme.surface())?;
            }
            writeln!(writer)?;
        } else {
            for morpheme in morphemes.iter() {
                write_morpheme(&mut writer, &morpheme, args.all)?;
            }
            writeln!(writer, "EOS")?;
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
