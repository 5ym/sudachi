#!/usr/bin/env bash
set -euo pipefail

# Build a self-contained Sudachi CLI. The dictionary and runtime resources are
# embedded at compile time; a private temporary directory is used only while
# the process runs because sudachi.rs 0.6.11's loader accepts dictionary paths.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SUDACHI_VERSION="${SUDACHI_VERSION:-0.6.11}"
DICT_VERSION="${DICT_VERSION:-$(cat "$ROOT/sudachidict.version")}"
DICT_TYPE="${DICT_TYPE:-core}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

curl -fsSL "https://github.com/WorksApplications/sudachi.rs/archive/refs/tags/v${SUDACHI_VERSION}.tar.gz" \
  | tar -xz -C "$WORK" --strip-components=1

curl -fsSL -o "$WORK/dict.zip" \
  "https://d2ej7fkh96fzlu.cloudfront.net/sudachidict/sudachi-dictionary-${DICT_VERSION}-${DICT_TYPE}.zip"
unzip -p "$WORK/dict.zip" "*/system_${DICT_TYPE}.dic" > "$WORK/system.dic"
test -s "$WORK/system.dic"

# Use this repository's runtime settings, but make all resource paths relative
# so they resolve inside the temporary directory created by the executable.
mkdir -p "$WORK/resources"
sed 's|/opt/sudachi/||g' "$ROOT/sudachi.json" > "$WORK/resources/sudachi.json"
cp "$WORK/resources/sudachi.json" "$WORK/sudachi.json"

export SUDACHI_DICT_PATH="$WORK/system.dic"
export SUDACHI_CHAR_DEF_PATH="$WORK/resources/char.def"
export SUDACHI_UNK_DEF_PATH="$WORK/resources/unk.def"
export SUDACHI_REWRITE_DEF_PATH="$WORK/resources/rewrite.def"

python3 - "$WORK" <<'PY'
from pathlib import Path
import os, sys

root = Path(sys.argv[1])
main = root / "sudachi-cli/src/main.rs"
source = main.read_text()

# The upstream feature declares this placeholder but does not consume it.
source = source.replace(
    '#[cfg(feature = "bake_dictionary")]\nconst BAKED_DICTIONARY_BYTES: &[u8] = include_bytes!(env!("SUDACHI_DICT_PATH"));\n',
    ""
)

source = source.replace(
    "use std::fs::File;\n",
    "use std::fs::{self, File};\n"
)
source = source.replace(
    "use std::path::PathBuf;\n",
    "use std::path::PathBuf;\nuse tempfile::TempDir;\n"
)
source = source.replace(
    "use sudachi::prelude::*;\n",
    """use sudachi::prelude::*;

#[cfg(feature = "bake_dictionary")]
const BAKED_DICTIONARY_BYTES: &[u8] = include_bytes!(env!("SUDACHI_DICT_PATH"));
#[cfg(feature = "bake_dictionary")]
const BAKED_CHAR_DEF_BYTES: &[u8] = include_bytes!(env!("SUDACHI_CHAR_DEF_PATH"));
#[cfg(feature = "bake_dictionary")]
const BAKED_UNK_DEF_BYTES: &[u8] = include_bytes!(env!("SUDACHI_UNK_DEF_PATH"));
#[cfg(feature = "bake_dictionary")]
const BAKED_REWRITE_DEF_BYTES: &[u8] = include_bytes!(env!("SUDACHI_REWRITE_DEF_PATH"));
#[cfg(feature = "bake_dictionary")]
const BAKED_CONFIG_BYTES: &[u8] = include_bytes!("../../sudachi.json");

#[cfg(feature = "bake_dictionary")]
fn materialize_embedded_assets() -> TempDir {
    let dir = tempfile::tempdir().expect("Failed to create temporary resource directory");
    for (name, bytes) in [
        ("system.dic", BAKED_DICTIONARY_BYTES),
        ("char.def", BAKED_CHAR_DEF_BYTES),
        ("unk.def", BAKED_UNK_DEF_BYTES),
        ("rewrite.def", BAKED_REWRITE_DEF_BYTES),
    ] {
        fs::write(dir.path().join(name), bytes)
            .unwrap_or_else(|e| panic!("Failed to materialize embedded {name}: {e}"));
    }
    let config = String::from_utf8_lossy(BAKED_CONFIG_BYTES)
        .replace("__SUDACHI_RESOURCE_DIR__", dir.path().to_str().expect("temporary path is not UTF-8"));
    fs::write(dir.path().join("sudachi.json"), config)
        .expect("Failed to materialize embedded sudachi.json");
    dir
}
"""
)
source = source.replace(
    "    // input: stdin or file\n",
    """    // The embedded assets are written to a private temporary directory because
    // this sudachi.rs version loads the system dictionary through a file path.
    // The executable remains self-contained; no asset files need to be installed.
    #[cfg(feature = "bake_dictionary")]
    let embedded_assets = materialize_embedded_assets();

    // input: stdin or file
"""
)
source = source.replace(
    """    let config = Config::new(
        args.config_file.clone(),
        args.resource_dir.clone(),
        args.dictionary_path.clone(),
    )""",
    """    let config = Config::new(
        args.config_file.clone().or_else(|| {
            #[cfg(feature = "bake_dictionary")]
            { Some(embedded_assets.path().join("sudachi.json")) }
            #[cfg(not(feature = "bake_dictionary"))]
            { None }
        }),
        args.resource_dir.clone().or_else(|| {
            #[cfg(feature = "bake_dictionary")]
            {
                if args.config_file.is_none() {
                    Some(embedded_assets.path().to_path_buf())
                } else {
                    None
                }
            }
            #[cfg(not(feature = "bake_dictionary"))]
            { None }
        }),
        args.dictionary_path.clone().or_else(|| {
            #[cfg(feature = "bake_dictionary")]
            {
                // An explicitly supplied config file owns its dictionary setting.
                if args.config_file.is_none() {
                    Some(embedded_assets.path().join("system.dic"))
                } else {
                    None
                }
            }
            #[cfg(not(feature = "bake_dictionary"))]
            { None }
        }),
    )"""
)
if "materialize_embedded_assets" not in source or "embedded_assets.path().join" not in source:
    raise SystemExit("Could not apply embedded-asset patch cleanly")
main.write_text(source)

manifest = root / "sudachi-cli/Cargo.toml"
cargo = manifest.read_text()
if 'tempfile = ' not in cargo:
    cargo = cargo.replace('memmap2 = "0.9" # MIT/Apache 2.0\n',
                          'memmap2 = "0.9" # MIT/Apache 2.0\ntempfile = "3" # MIT/Apache 2.0\n')
manifest.write_text(cargo)
PY

# Ensure the runtime assets expected by the build exist in the pinned source.
for asset in char.def unk.def rewrite.def; do
  test -s "$WORK/resources/$asset"
done

(
  cd "$WORK"
  if [ -n "${RUST_TARGET:-}" ]; then
    cargo build --release -p sudachi-cli --features bake_dictionary --target "$RUST_TARGET"
    BIN="target/$RUST_TARGET/release/sudachi"
  else
    cargo build --release -p sudachi-cli --features bake_dictionary
    BIN="target/release/sudachi"
  fi
  cp "$BIN" "$WORK/sudachi-cli-bin"
)

OUT="${OUTPUT:-$ROOT/dist/sudachi}"
mkdir -p "$(dirname "$OUT")"
cp "$WORK/sudachi-cli-bin" "$OUT"
chmod +x "$OUT"
echo "Built self-contained executable: $OUT"
