//! `libghostty-vt 1.1.0` 链接脚本：查找或校验本地已准备好的预编译 / 静态库目录并输出链接指令。
//!
//! 准备命令（六平台统一，含 SHA-256 校验）：
//!   `node scripts/release.mjs ghostty-vt [--target <Rust 目标>]`
//! 也可通过 `TERMLET_GHOSTTY_VT_DIR` 显式指向包含 `lib/`（Windows 另含 `bin/ghostty-vt.dll`）的目录。

use std::path::{Path, PathBuf};

const GHOSTTY_VT_VERSION: &str = "1.1.0";

fn main() {
    println!("cargo:rerun-if-env-changed=TERMLET_GHOSTTY_VT_DIR");
    println!("cargo:rerun-if-env-changed=TERMLET_GHOSTTY_VT_STATIC");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target = std::env::var("TARGET").expect("缺少 TARGET 环境变量");

    let root = resolve_prefix(&target, &target_os).unwrap_or_else(|msg| panic!("{msg}"));
    let lib_dir = root.join("lib");
    assert!(
        lib_dir.is_dir(),
        "libghostty-vt 库目录不存在：{}（请运行 `node scripts/release.mjs ghostty-vt --target {target}` 或设置 TERMLET_GHOSTTY_VT_DIR）",
        lib_dir.display()
    );

    println!("cargo:rustc-link-search=native={}", lib_dir.display());

    let force_static = std::env::var("TERMLET_GHOSTTY_VT_STATIC")
        .ok()
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));

    match target_os.as_str() {
        "windows" => {
            if force_static && target_env != "msvc" {
                let lib_file = lib_dir.join("ghostty-vt-static.lib");
                println!("cargo:rerun-if-changed={}", lib_file.display());
                println!("cargo:rustc-link-lib=static=ghostty-vt-static");
                println!("cargo:rustc-link-lib=ntdll");
            } else {
                // 官方 Windows 预编译包中 ghostty-vt.lib 是 ghostty-vt.dll 的导入库，MSVC link.exe 直接支持
                let lib_file = lib_dir.join("ghostty-vt.lib");
                assert!(
                    lib_file.is_file(),
                    "缺少导入库：{}（请运行 `node scripts/release.mjs ghostty-vt --target {target}`）",
                    lib_file.display()
                );
                println!("cargo:rerun-if-changed={}", lib_file.display());
                println!("cargo:rustc-link-lib=dylib=ghostty-vt");

                let bin_dir = root.join("bin");
                let dll = bin_dir.join("ghostty-vt.dll");
                if dll.is_file() {
                    println!("cargo:rerun-if-changed={}", dll.display());
                    // Cargo / cargo-nextest 会自动把位于 OUT_DIR 内的 native 搜索路径加入运行期 PATH：
                    // 把 DLL 同步进 OUT_DIR，让 `cargo test` / `cargo nextest` / `cargo run` 无需手动配 PATH。
                    if let Some(out_dir) = std::env::var_os("OUT_DIR") {
                        let out_dir = PathBuf::from(out_dir);
                        sync_dll_to(&dll, &out_dir.join("ghostty-vt.dll"));
                        println!("cargo:rustc-link-search=native={}", out_dir.display());
                    }
                    // 同时同步到 profile 输出目录（target/debug 或 target/release），直接运行构建出的 exe 也能找到
                    sync_dll_to_profile_dir(&dll);
                }
            }
        }
        "macos" | "linux" => {
            let static_a = lib_dir.join("libghostty-vt.a");
            if static_a.is_file() || force_static {
                assert!(
                    static_a.is_file(),
                    "缺少静态库：{}（请运行 `node scripts/release.mjs ghostty-vt --target {target}`）",
                    static_a.display()
                );
                println!("cargo:rerun-if-changed={}", static_a.display());
                println!("cargo:rustc-link-lib=static=ghostty-vt");
            } else {
                println!("cargo:rustc-link-lib=dylib=ghostty-vt");
            }
        }
        other => panic!("暂不支持目标系统：{other}"),
    }
}

fn resolve_prefix(target: &str, target_os: &str) -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("TERMLET_GHOSTTY_VT_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }

    // macOS 官方 XCFramework 内含 arm64 + x86_64 通用静态库，优先查目标目录再查共用的 apple-darwin 目录
    let mut slots: Vec<&str> = vec![target];
    if target_os == "macos" {
        slots.push("apple-darwin");
    }

    // 1. 沿 OUT_DIR 祖先向上找 Cargo 的 target 目录（自动适配自定义 CARGO_TARGET_DIR 与交叉编译目录）
    if let Some(out_dir) = std::env::var_os("OUT_DIR") {
        let out_path = PathBuf::from(out_dir);
        for ancestor in out_path.ancestors() {
            for slot in &slots {
                let cand = ancestor
                    .join("ghostty-vt")
                    .join(GHOSTTY_VT_VERSION)
                    .join(slot);
                if cand.join("lib").is_dir() {
                    return Ok(cand);
                }
            }
        }
    }

    // 2. 回退到工作区根部的 target/
    let manifest_dir = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").map_err(|e| format!("缺少 CARGO_MANIFEST_DIR：{e}"))?,
    );
    let workspace_target = manifest_dir.join("..").join("..").join("target");
    for slot in &slots {
        let cand = workspace_target
            .join("ghostty-vt")
            .join(GHOSTTY_VT_VERSION)
            .join(slot);
        if cand.join("lib").is_dir() {
            return Ok(cand);
        }
    }

    let expected = workspace_target
        .join("ghostty-vt")
        .join(GHOSTTY_VT_VERSION)
        .join(if target_os == "macos" {
            "apple-darwin"
        } else {
            target
        });
    Err(format!(
        "找不到 libghostty-vt {GHOSTTY_VT_VERSION} 安装目录（期望 {}）。\n\
         请先在仓库根目录运行：node scripts/release.mjs ghostty-vt --target {target}\n\
         或设置环境变量 TERMLET_GHOSTTY_VT_DIR 指向包含 lib/ 的目录。",
        expected.display()
    ))
}

/// 把 `ghostty-vt.dll` 同步到当前 profile 的输出目录（如 `target/debug`、`target/release`），方便直接运行构建出的程序。
fn sync_dll_to_profile_dir(dll: &Path) {
    let Some(out_dir) = std::env::var_os("OUT_DIR") else {
        return;
    };
    // 兼容新旧 Cargo 目录布局：找到祖先目录 `build` 的上一级即为 `<target>/<profile>`
    let out_path = PathBuf::from(out_dir);
    let Some(profile_dir) = out_path
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
    else {
        return;
    };
    if !profile_dir.is_dir() {
        return;
    }
    sync_dll_to(dll, &profile_dir.join("ghostty-vt.dll"));
}

fn sync_dll_to(src: &Path, dst: &Path) {
    let same = match (std::fs::metadata(src), std::fs::metadata(dst)) {
        (Ok(src_m), Ok(dst_m)) => {
            src_m.len() == dst_m.len() && src_m.modified().ok() == dst_m.modified().ok()
        }
        _ => false,
    };
    if !same {
        // 目标可能正被运行中的程序占用：复制失败时不中断编译
        let _ = std::fs::copy(src, dst);
    }
}
