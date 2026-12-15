//! PDQ, Meta's perceptual hash of an image, computed here: 256 bits that
//! the same picture, re-encoded, resized or slightly changed, hashes to
//! within a few bits of, which is all a list of known images is checked
//! by ([`super::arachnid`]).
//!
//! The image is decoded as grain-serve decodes any (`image`), turned as
//! its EXIF orientation says, so that it is hashed as it is shown, and, as
//! darwinium's `pdqhash` does before hashing, resized to at most
//! [`EDGE`] a side first: PDQ reads it at 64 by 64 either way. The hash is
//! then `pdqhash`'s, bit for bit Meta's reference on those pixels.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::{DynamicImage, ImageDecoder, ImageReader};

/// A PDQ hash.
pub type Hash = [u8; 32];

/// The longest side an image is hashed at, as `pdqhash` downsamples.
pub const EDGE: u32 = 512;

/// The shortest side worth a hash, as `pdqhash` judges: below it, the
/// picture says too little to match anything.
pub const LEAST: u32 = 5;

/// The PDQ hash of `bytes`, a PNG, JPEG or WebP; none for an image under
/// [`LEAST`] pixels a side. Fails on what is not such an image.
pub fn hash(bytes: &[u8]) -> anyhow::Result<Option<Hash>> {
    let reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(hash_image(image))
}

/// The PDQ hash of `frame`, a clip's frame as decoded
/// ([`crate::clip::frames`]); none for one under [`LEAST`] pixels a side.
pub fn hash_frame(frame: image::RgbImage) -> Option<Hash> {
    hash_image(DynamicImage::ImageRgb8(frame))
}

/// The PDQ hash of `image`, turned as it is shown.
fn hash_image(mut image: DynamicImage) -> Option<Hash> {
    let (w, h) = (image.width(), image.height());
    if w < LEAST || h < LEAST {
        return None;
    }
    if w > EDGE || h > EDGE {
        image = image.thumbnail_exact(w.min(EDGE), h.min(EDGE));
    }
    let rgb = image.to_rgb8();
    let (w, h) = rgb.dimensions();
    let rgb = pdqhash::image::RgbImage::from_raw(w, h, rgb.into_raw()).expect("its own size");
    let image = pdqhash::image::DynamicImage::ImageRgb8(rgb);
    Some(pdqhash::generate_pdq_full_size(&image).0)
}

/// `hash` as the services take it: base64.
pub fn encode(hash: &Hash) -> String {
    STANDARD.encode(hash)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A PNG `w` by `h` of a gradient: red across, green down, blue
    /// banded. Nothing anyone would post; a picture all the same, as a
    /// solid colour, which PDQ reads as no picture at all, is not.
    pub fn gradient(w: u32, h: u32) -> Vec<u8> {
        let image = image::RgbImage::from_fn(w, h, |x, y| {
            let (r, g) = (x * 255 / (w - 1), y * 255 / (h - 1));
            image::Rgb([r as u8, g as u8, ((x + y) % 256) as u8])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn hex(hash: &Hash) -> String {
        hash.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn a_fixed_image_hashes_to_its_known_hash() {
        // 640 by 480, so resized to 512 by 480 first.
        let hash = super::hash(&gradient(640, 480)).unwrap().unwrap();
        let known = "d6a02abad6756bffd61083553ea2835f3ea0d41a29f5941aabf5bca0214f9ca0";
        assert_eq!(hex(&hash), known);
        assert_eq!(
            encode(&hash),
            "1qAqutZ1a//WEINVPqKDXz6g1Bop9ZQaq/W8oCFPnKA="
        );
        // Again, the same; and the same picture halved and saved as a
        // JPEG, within PDQ's usual 31 bits of it.
        assert_eq!(super::hash(&gradient(640, 480)).unwrap().unwrap(), hash);
        let big = image::load_from_memory(&gradient(640, 480)).unwrap();
        let small = big.resize_exact(320, 240, image::imageops::FilterType::Triangle);
        let mut jpeg = std::io::Cursor::new(Vec::new());
        small.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        let small = super::hash(&jpeg.into_inner()).unwrap().unwrap();
        let apart: u32 = hash
            .iter()
            .zip(small)
            .map(|(a, b)| (a ^ b).count_ones())
            .sum();
        assert!(apart <= 31, "{apart} bits apart");
    }

    #[test]
    fn too_small_is_no_hash_and_not_an_image_fails() {
        assert_eq!(super::hash(&gradient(4, 100)).unwrap(), None);
        assert_eq!(super::hash(&gradient(100, 4)).unwrap(), None);
        assert!(super::hash(&gradient(5, 5)).unwrap().is_some());
        assert!(super::hash(b"<html>").is_err());
    }
}
