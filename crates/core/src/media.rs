//! Images and files that a page asks for by itself. Mostly the web server answers these, and there is no trace. They
//! reach PHP when the file isn't there: then the site makes it first, or says that it is missing.

use crate::analysis::Request;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    /// An image in another size, which Craft makes when it is asked for.
    Transform,
    Image,
    /// Video, sound, fonts, styles and scripts.
    File,
}

/// What Craft calls making an image, wherever its actions start: that can be set.
const TRANSFORMS: [&str; 4] = [
    "assets/generate-transform",
    "assets/generate-fallback-transform",
    "assets/generate-thumb",
    "assets/thumb",
];
const IMAGES: [&str; 11] = [
    "jpg", "jpeg", "png", "gif", "webp", "avif", "svg", "ico", "bmp", "tif", "tiff",
];
/// Not what people open themselves, such as a PDF, or what other programs read, such as `sitemap.xml`.
const FILES: [&str; 18] = [
    "mp4", "webm", "mov", "m4v", "ogv", "m3u8", "vtt", "mp3", "m4a", "ogg", "wav", "lottie", "woff", "woff2", "ttf",
    "css", "js", "map",
];

impl Request {
    /// `None` for a page, and for everything else that isn't an image or file for a page.
    pub fn media(&self) -> Option<Media> {
        if self.method != "GET" {
            return None;
        }
        let ends = |text: &str| {
            let text = text.to_ascii_lowercase().replace("%2f", "/");
            TRANSFORMS.iter().any(|action| {
                text.strip_suffix(action)
                    .is_some_and(|before| before.is_empty() || before.ends_with('/'))
            })
        };
        // `/index.php?p=actions/assets/generate-transform`, and `?action=assets/generate-transform`.
        let mut values = self.query.iter().flat_map(|query| query.split('&')).filter_map(|part| {
            let (name, value) = part.split_once('=')?;
            ["p", "action"].contains(&name).then_some(value)
        });
        if ends(&self.path) || values.any(ends) {
            return Some(Media::Transform);
        }
        let name = self.path.rsplit('/').next()?;
        let extension = name.rsplit_once('.')?.1.to_ascii_lowercase();
        if IMAGES.contains(&extension.as_str()) {
            Some(Media::Image)
        } else {
            FILES.contains(&extension.as_str()).then_some(Media::File)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media(method: &str, address: &str) -> Option<Media> {
        let (path, query) = match address.split_once('?') {
            Some((path, query)) => (path, Some(query.to_owned())),
            None => (address, None),
        };
        let request = Request {
            trace_id: String::new(),
            method: method.into(),
            host: None,
            path: path.into(),
            query,
            status: Some(500),
            started_at_ms: 0,
            page_load: false,
            partial: false,
        };
        request.media()
    }

    #[test]
    fn tells_images_and_files_from_pages_and_other_work() {
        for address in [
            "/actions/assets/generate-transform?transformId=12",
            "/en/actions/assets/generate-transform?transformId=12",
            "/index.php/actions/assets/generate-fallback-transform?transform=abc",
            "/index.php?p=actions/assets/generate-transform&transformId=12",
            "/index.php?p=actions%2Fassets%2Fgenerate-transform&transformId=12",
            "/index.php?action=assets/generate-thumb",
        ] {
            assert_eq!(media("GET", address), Some(Media::Transform), "{address}");
        }
        for address in ["/uploads/boat.JPG", "/storage/a.b/boat.webp?w=300", "/favicon.ico"] {
            assert_eq!(media("GET", address), Some(Media::Image), "{address}");
        }
        for address in ["/uploads/harbour.mp4", "/dist/app.js", "/livewire/livewire.min.js?id=1"] {
            assert_eq!(media("GET", address), Some(Media::File), "{address}");
        }
        for address in [
            "/",
            "/about",
            "/index.php?p=about",
            "/news/version-2.0",
            "/sitemap.xml",
            "/report.pdf",
            "/jpg",
            "/boat.jpg/details",
            "/actions/queue/run",
            "/api/prices",
            "/my-assets/generate-transform-guide",
            "/search?q=assets/generate-transform",
            "/not-assets/generate-transform",
            "",
        ] {
            assert_eq!(media("GET", address), None, "{address}");
        }
        assert_eq!(media("POST", "/actions/assets/generate-transform"), None);
    }
}
