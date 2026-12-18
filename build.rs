use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;

const ICONS: &[(&str, &str)] = &[
    ("lock_1", "assets/icons/lock-1.png"),
    ("lock_1_notification", "assets/icons/lock-1_notification.png"),
    ("lock_1_white", "assets/icons/lock-1_white.png"),
    (
        "lock_1_white_notification",
        "assets/icons/lock-1_white_notification.png",
    ),
    ("lock_9", "assets/icons/lock-9.png"),
    ("lock_9_notification", "assets/icons/lock-9_notification.png"),
    ("lock_9_white", "assets/icons/lock-9_white.png"),
    (
        "lock_9_white_notification",
        "assets/icons/lock-9_white_notification.png",
    ),
    ("lock_10", "assets/icons/lock-10.png"),
    (
        "lock_10_notification",
        "assets/icons/lock-10_notification.png",
    ),
    ("lock_10_white", "assets/icons/lock-10_white.png"),
    (
        "lock_10_white_notification",
        "assets/icons/lock-10_white_notification.png",
    ),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto/management_interface.proto");
    tonic_prost_build::configure()
        .build_server(false)
        .compile_protos(&["proto/management_interface.proto"], &["proto"])?;

    let out_dir = PathBuf::from(std::env::var("OUT_DIR")?);
    for (name, path) in ICONS {
        println!("cargo:rerun-if-changed={path}");
        let argb = decode_png_to_argb32(path)?;
        std::fs::write(out_dir.join(format!("{name}.argb")), argb)?;
    }

    Ok(())
}

fn decode_png_to_argb32(path: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0u8; reader.output_buffer_size().ok_or("png buffer overflow")?];
    let info = reader.next_frame(&mut buf)?;
    let bytes = &buf[..info.buffer_size()];

    if info.width != 48 || info.height != 48 {
        return Err(format!(
            "{path}: expected 48x48 icon, got {}x{}",
            info.width, info.height
        )
        .into());
    }

    let mut argb = Vec::with_capacity((info.width * info.height * 4) as usize);
    match info.color_type {
        png::ColorType::Rgba => {
            for px in bytes.as_chunks::<4>().0 {
                argb.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
            }
        }
        png::ColorType::Rgb => {
            for px in bytes.as_chunks::<3>().0 {
                argb.extend_from_slice(&[0xFF, px[0], px[1], px[2]]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for px in bytes.as_chunks::<2>().0 {
                argb.extend_from_slice(&[px[1], px[0], px[0], px[0]]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in bytes {
                argb.extend_from_slice(&[0xFF, g, g, g]);
            }
        }
        other => {
            return Err(format!("{path}: unsupported decoded color type {other:?}").into());
        }
    }

    Ok(argb)
}
