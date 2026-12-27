//! 把圖示、版本資訊與 manifest（requireAdministrator + DPI）編進 RedeemHelper.exe。
//!
//! - 只作用在 exe；cargo test 與範例的執行檔不會帶 requireAdministrator。
//! - MSVC 用 Windows SDK 的 rc.exe；GNU 用 windres（完整的 MinGW-w64 才有，例如 WinLibs）。
//! - GNU 要搭配 `-Clink-self-contained=yes`（build.ps1 會加），否則 MinGW 的 gcc 會另外連結一份 asInvoker manifest。

use std::path::{Path, PathBuf};

#[path = "src/icon_shape.rs"]
mod icon_shape;

const EXE: &str = "RedeemHelper";

fn main() {
    for f in ["build.rs", "app.manifest", "src/icon_shape.rs"] {
        println!("cargo:rerun-if-changed={f}");
    }
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    if env("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let root = PathBuf::from(env("CARGO_MANIFEST_DIR"));
    if env("CARGO_CFG_TARGET_ENV") == "gnu" {
        // rustup 內建的精簡 mingw 沒有附 libshlwapi.a，但 eframe 依賴的 webbrowser 會連結它。
        // 需要的函式其實已由 windows-targets 提供，所以放一個空檔讓連結器找得到即可。
        println!("cargo:rustc-link-search=native={}", root.join("link").display());
    }

    // 資源編譯器不一定支援中文路徑，所以先複製到輸出資料夾
    let out = PathBuf::from(env("OUT_DIR"));
    let (ico, manifest, rc) = (out.join("app.ico"), out.join("app.manifest"), out.join("app.rc"));
    std::fs::write(&ico, make_ico(&[16, 20, 24, 32, 40, 48, 64, 256])).unwrap();
    std::fs::copy(root.join("app.manifest"), &manifest).unwrap();
    std::fs::write(&rc, resource_script(&ico, &manifest, &env("CARGO_PKG_VERSION"), &env("CARGO_PKG_REPOSITORY"))).unwrap();
    embed_resource::compile(&rc, embed_resource::NONE).manifest_required().unwrap();
}

fn resource_script(ico: &Path, manifest: &Path, version: &str, url: &str) -> String {
    let path = |p: &Path| p.display().to_string().replace('\\', "/");
    let mut nums = version.split(['.', '-', '+']).map(|p| p.parse::<u16>().unwrap_or(0)).chain([0; 3]);
    let (a, b, c) = (nums.next().unwrap(), nums.next().unwrap(), nums.next().unwrap());
    format!(
        r#"#pragma code_page(65001)
1 ICON "{ico}"
1 24 "{manifest}"
1 VERSIONINFO
FILEVERSION {a},{b},{c},0
PRODUCTVERSION {a},{b},{c},0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040404b0"
    BEGIN
      VALUE "CompanyName", "XiaoYu0708"
      VALUE "FileDescription", "{EXE} 燕雲十六聲兌換碼自動兌換"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "{EXE}"
      VALUE "LegalCopyright", "XiaoYu0708"
      VALUE "OriginalFilename", "{EXE}.exe"
      VALUE "ProductName", "{EXE}"
      VALUE "ProductVersion", "{version}"
      VALUE "Comments", "{url}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0404, 1200
  END
END
"#,
        ico = path(ico),
        manifest = path(manifest),
    )
}

/// 多尺寸 .ico（每個尺寸一張 32 位元 BGRA 的 DIB，加上全 0 的 AND 遮罩）
fn make_ico(sizes: &[usize]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = sizes
        .iter()
        .map(|&n| {
            let rgba = icon_shape::app_icon_rgba(n);
            let mask = n.div_ceil(32) * 4 * n;
            let mut d = Vec::new();
            for v in [40u32, n as u32, (n * 2) as u32] {
                d.extend(v.to_le_bytes());
            }
            d.extend(1u16.to_le_bytes()); // planes
            d.extend(32u16.to_le_bytes()); // bit count
            d.extend(0u32.to_le_bytes()); // BI_RGB
            d.extend(((n * n * 4 + mask) as u32).to_le_bytes());
            d.extend([0u8; 16]); // 解析度、調色盤
            for row in rgba.chunks_exact(n * 4).rev() {
                for p in row.chunks_exact(4) {
                    d.extend([p[2], p[1], p[0], p[3]]);
                }
            }
            d.resize(d.len() + mask, 0);
            d
        })
        .collect();
    let mut ico = vec![0, 0, 1, 0];
    ico.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len();
    for (&n, img) in sizes.iter().zip(&images) {
        let b = if n >= 256 { 0 } else { n as u8 };
        ico.extend([b, b, 0, 0, 1, 0, 32, 0]);
        ico.extend((img.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        offset += img.len();
    }
    ico.extend(images.concat());
    ico
}
