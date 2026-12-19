use std::process::Command;

fn run_cmd(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn main() {
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/refs");

    let git_full = run_cmd("git", &["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let git_short =
        run_cmd("git", &["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let build_date =
        run_cmd("git", &["show", "-s", "--format=%cs", "HEAD"]).unwrap_or_else(|| "unknown".into());

    println!("cargo:rustc-env=ARGBFY_GIT_HASH={git_full}");
    println!("cargo:rustc-env=ARGBFY_GIT_SHORT={git_short}");
    println!("cargo:rustc-env=ARGBFY_BUILD_DATE={build_date}");
}
