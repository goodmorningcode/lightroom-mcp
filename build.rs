use std::{env, fs, path::PathBuf};

fn main() {
    let plugin = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("plugin/LightroomMCP.lrplugin");
    println!("cargo:rerun-if-changed={}", plugin.display());
    let mut files: Vec<_> = fs::read_dir(&plugin)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap() != "bridge-home.json")
        .filter(|p| matches!(p.extension().and_then(|s| s.to_str()), Some("lua" | "json")))
        .collect();
    files.sort();
    let mut source = String::from("pub const PLUGIN_FILES: &[(&str, &[u8])] = &[\n");
    for path in files {
        source.push_str(&format!(
            "({:?}, include_bytes!({:?})),\n",
            path.file_name().unwrap(),
            path
        ));
    }
    source.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("plugin_files.rs"),
        source,
    )
    .unwrap();
}
