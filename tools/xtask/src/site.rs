//! Tests of piqueld.dev's page, `apps/site/index.html`.

use std::fs;
use std::path::Path;

/// An `<img>` or `<source>` of the page that declares its size.
struct Picture<'a> {
    /// The file it shows, relative to `apps/site`.
    file: &'a str,
    /// Its `width` attribute, in CSS pixels.
    width: u32,
    /// Its `height` attribute, in CSS pixels.
    height: u32,
}

impl<'a> Picture<'a> {
    /// The pictures of `page` with both a `width` and a `height`.
    fn all(page: &'a str) -> impl Iterator<Item = Self> {
        page.split('<').filter_map(|tag| {
            let tag = tag.split_once('>')?.0;
            if !(tag.starts_with("img ") || tag.starts_with("source ")) {
                return None;
            }
            let attribute = |name: &str| {
                let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
                Some(rest.split_once('"')?.0)
            };
            let size = |name| {
                attribute(name).map(|value| value.parse().expect("a picture's size is a number"))
            };
            Some(Self {
                file: attribute("srcset").or_else(|| attribute("src"))?,
                width: size("width")?,
                height: size("height")?,
            })
        })
    }

    /// The width and height, in pixels, of its PNG file in `site`.
    fn pixels(&self, site: &Path) -> (u32, u32) {
        let png = fs::read(site.join(self.file)).expect("the picture's file reads");
        let number = |at: usize| {
            let bytes = png.get(at..at + 4).expect("a PNG's header holds its size");
            u32::from_be_bytes(bytes.try_into().expect("four bytes make a u32"))
        };
        (number(16), number(20))
    }
}

#[test]
fn pictures_declare_a_third_of_their_pixel_size() {
    let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/site");
    let page = fs::read_to_string(site.join("index.html")).expect("the page reads");
    let pictures: Vec<_> = Picture::all(&page).collect();
    assert!(!pictures.is_empty(), "the page declares no picture's size");
    let wrong: Vec<_> = pictures
        .iter()
        .filter_map(|picture| {
            let (width, height) = picture.pixels(&site);
            ((picture.width * 3, picture.height * 3) != (width, height)).then(|| {
                format!(
                    "{} is {width}×{height} pixels: give it width=\"{}\" height=\"{}\", not {}×{}",
                    picture.file,
                    width / 3,
                    height / 3,
                    picture.width,
                    picture.height
                )
            })
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
