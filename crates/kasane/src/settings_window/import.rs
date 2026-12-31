//! 他の入力メソッドのファイルの読み込み。

use std::{fs, io, path::Path};

use gpui_kit::{Context, PathPromptOptions};

use super::notice::failure;

/// 利用者が選んだファイル。失敗の説明で使う。
pub(super) const CHOSEN_FILE: &str = "選んだファイル";

/// UTF-16(リトルエンディアン)のファイルの先頭にある目印。
const UTF16_MARK: [u8; 2] = [0xFF, 0xFE];

/// 利用者にファイルを 1 つ選ばせ、`import` に渡す。
pub(super) fn choose_file<T: 'static>(cx: &Context<T>, import: fn(&mut T, &Path, &mut Context<T>)) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("読み込む".into()),
    });
    cx.spawn(async move |this, cx| {
        // 選択の中止と、ウィンドウを閉じた後の結果は無視する。
        let Ok(Ok(Some(paths))) = paths.await else {
            return;
        };
        for file in paths {
            drop(this.update(cx, |this, cx| import(this, &file, cx)));
        }
    })
    .detach();
}

/// 文字列のファイルを読む。他の IME は、UTF-16 で書き出すことがある。
///
/// 読み取れない場合は、利用者に示す説明を返す。
pub(super) fn read_text(file: &Path) -> Result<String, String> {
    decode(file).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            "文字コードを判別できない。ファイルを UTF-8 または UTF-16 で保存する。".to_owned()
        } else {
            failure("ファイルを読み取れない", CHOSEN_FILE, &error)
        }
    })
}

fn decode(file: &Path) -> io::Result<String> {
    let bytes = fs::read(file)?;
    let text = match bytes.strip_prefix(&UTF16_MARK) {
        Some(bytes) => {
            let units: Vec<u16> = bytes
                .as_chunks()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            String::from_utf16(&units).map_err(|_| io::ErrorKind::InvalidData)?
        }
        None => String::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData)?,
    };
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_files_of_other_input_methods() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("words.txt");
        let text = "あい\t藍\t名詞\r\nかさね\t襲\t固有名詞\r\n";
        let utf16: Vec<u8> = UTF16_MARK
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        for bytes in [text.as_bytes(), &utf16] {
            fs::write(&file, bytes).unwrap();
            assert_eq!(read_text(&file).unwrap(), text);
        }
        fs::write(&file, b"\x82\xA0\t\x97\x95").unwrap();
        assert!(read_text(&file).unwrap_err().contains("文字コード"));
    }
}
