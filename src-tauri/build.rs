fn main() {
    // package.json holds the one version number (tauri.conf.json points at it too).
    // Make it available to code that runs without the app, such as the MCP server.
    println!("cargo:rerun-if-changed=../package.json");
    let package = std::fs::read_to_string("../package.json").expect("package.json");
    let version = package
        .split("\"version\"")
        .nth(1)
        .and_then(|rest| rest.split('"').nth(1))
        .expect("a version in package.json");
    println!("cargo:rustc-env=APP_VERSION={version}");
    tauri_build::build()
}
