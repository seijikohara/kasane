//! llama.cpp が必要とする、clang の実行時ライブラリをリンクする。
//!
//! llama.cpp の Metal の処理は、macOS の版を `@available` で確かめる。clang は確かめる
//! 処理を実行時ライブラリに置くが、rustc は既定のライブラリをリンクしない。

use std::{path::Path, process::Command};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let output = Command::new("cc")
        .arg("--print-resource-dir")
        .output()
        .expect("Command Line Tools の `cc` を実行できない");
    let directory = String::from_utf8(output.stdout).expect("`cc` の出力を読み取れない");
    let directory = Path::new(directory.trim()).join("lib/darwin");
    println!("cargo::rustc-link-search=native={}", directory.display());
    println!("cargo::rustc-link-lib=static=clang_rt.osx");
}
