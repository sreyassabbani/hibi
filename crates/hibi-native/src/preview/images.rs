//! Local Markdown attachments. Rune performs file loading and decoding off the UI thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rune::{Image, ImageCache, ImageError, Tx, Waker, col, el, text};

use super::{Ctx, Widget, reveal_source};
use crate::links::{decode_percent, unescape};
use crate::session::State;
use crate::{BODY, color};

#[derive(Default)]
pub struct Images {
    cache: Option<ImageCache>,
    entries: RefCell<HashMap<LocalImage, Load>>,
    /// Handles from the previous frame, kept until the next `begin()` so overlays can share them.
    previous: RefCell<HashMap<LocalImage, Load>>,
}

struct Load {
    image: Image,
    pending: bool,
}

impl Images {
    pub fn attach_waker(&mut self, waker: Waker) {
        self.cache = Some(ImageCache::new(waker));
    }

    pub fn decoded(&mut self) -> bool {
        let mut changed = false;
        for load in self.entries.get_mut().values_mut() {
            if load.pending && load.image.is_ready() {
                load.pending = false;
                changed = true;
            }
        }
        changed
    }

    pub fn begin(&self) -> ImageView<'_> {
        self.previous.replace(self.entries.take());
        ImageView { images: self }
    }

    /// Borrow the current frame's image view without dropping handles already loaded this frame.
    pub fn share(&self) -> ImageView<'_> {
        ImageView { images: self }
    }
}

/// Hold the handles used by the current document, including requests that are still decoding.
/// Dropping unused handles lets Rune release their pixels and cancel queued decode work.
pub struct ImageView<'a> {
    images: &'a Images,
}

impl ImageView<'_> {
    fn load(&mut self, path: LocalImage) -> Option<Image> {
        let cache = self.images.cache.as_ref()?;
        let mut entries = self.images.entries.borrow_mut();
        let load = entries.entry(path.clone()).or_insert_with(|| {
            self.images
                .previous
                .borrow_mut()
                .remove(&path)
                .unwrap_or_else(|| {
                    static NEXT: AtomicU64 = AtomicU64::new(0);
                    let mut key = [0; 32];
                    key[..10].copy_from_slice(b"hibi-local");
                    key[10..18]
                        .copy_from_slice(&NEXT.fetch_add(1, Ordering::Relaxed).to_le_bytes());
                    let image = cache.fetch_keyed(key, move |limit| {
                        path.read(limit)
                            .map(Into::into)
                            .map_err(|err| ImageError(err.to_string()))
                    });
                    Load {
                        image,
                        pending: true,
                    }
                })
        });
        Some(load.image.clone())
    }
}

/// The picture in the file at `path`, once it is decoded. `None` if it isn't one.
pub fn picture(s: &State, path: &Path) -> Option<rune::El> {
    let kind = path.extension()?.to_string_lossy().to_lowercase();
    if !matches!(
        kind.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" | "bmp"
    ) {
        return None;
    }
    let file = LocalImage {
        direct: path.to_owned(),
        fallback: None,
        website_path: false,
    };
    let image = s.images.begin().load(file)?;
    if !image.is_ready() {
        // Nothing yet, rather than a claim that it can't be opened.
        return Some(el());
    }
    let [w, h] = image.intrinsic_size()?;
    (w > 0.0 && h > 0.0).then(|| {
        el().pixels(image.pixels())
            .w(w)
            .max_w_full()
            .max_h_full()
            .aspect_ratio(w / h)
    })
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct LocalImage {
    direct: PathBuf,
    fallback: Option<(PathBuf, PathBuf)>,
    website_path: bool,
}

impl LocalImage {
    fn resolve(source: &str, note: Option<&Path>, workspace: Option<&Path>) -> Option<Self> {
        // An explicit file URL must be local and have no authority, including localhost.
        let file_url = source
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("file:"));
        let raw = if file_url {
            let path = source[5..].split(['?', '#']).next()?;
            if path.starts_with("//") {
                path.strip_prefix("//")
                    .filter(|path| path.starts_with('/'))?
            } else {
                path
            }
        } else {
            source
        };
        let path = decode_percent(raw).unwrap_or_else(|| raw.to_owned());
        if path.is_empty()
            || path.len() > 8192
            || path.contains(['\\', '\0'])
            || path.starts_with("//")
            || (file_url && !path.starts_with('/'))
            || path.split('/').next()?.contains(':')
        {
            return None;
        }
        let path = Path::new(&path);
        let folder = note.and_then(Path::parent);
        let direct = if path.is_absolute() {
            path.to_owned()
        } else {
            folder?.join(path)
        };
        let website_path = !file_url && path.is_absolute();
        let fallback = if website_path {
            workspace.or(folder).zip(path.strip_prefix("/").ok())
        } else if !path.is_absolute() {
            workspace.zip(Some(path))
        } else {
            None
        };
        Some(Self {
            direct,
            fallback: fallback.map(|(base, path)| (base.to_owned(), path.to_owned())),
            website_path,
        })
    }

    fn read(&self, limit: usize) -> io::Result<Vec<u8>> {
        let file = match open_regular(&self.direct) {
            Ok(file) => file,
            Err(err) => {
                let Some((base, path)) = &self.fallback else {
                    return Err(err);
                };
                let base = base.canonicalize()?;
                let candidates = [base.join(path), base.join("public").join(path)];
                let count = if self.website_path { 2 } else { 1 };
                candidates[..count]
                    .iter()
                    .filter_map(|path| path.canonicalize().ok())
                    .filter(|path| path.starts_with(&base))
                    .find_map(|path| open_regular(&path).ok())
                    .ok_or(err)?
            }
        };
        if file.metadata()?.len() > limit as u64 {
            return Err(io::Error::other(
                "The image exceeds the decoder's file size limit.",
            ));
        }
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(io::Error::other(
                "The image exceeds the decoder's file size limit.",
            ));
        }
        Ok(bytes)
    }
}

fn open_regular(path: &Path) -> io::Result<File> {
    // Check first: opening a named pipe would wait for a writer.
    if path.metadata()?.is_file() {
        File::open(path)
    } else {
        Err(io::Error::other(
            "The image path must point to a regular file.",
        ))
    }
}

impl Ctx<'_> {
    pub(super) fn image(
        &mut self,
        i: usize,
        s: &State,
        target: super::Target<'_>,
        images: &mut ImageView<'_>,
    ) -> bool {
        let Some(url) = self.child(i, "URL") else {
            return false;
        };
        let Some(close) = self.kids[i]
            .iter()
            .copied()
            .find(|&k| self.kind(k) == "LinkMark" && self.text(k) == "]")
        else {
            return false;
        };
        let source = self.text(url);
        let source = source
            .strip_prefix('<')
            .and_then(|s| s.strip_suffix('>'))
            .unwrap_or(source);
        let note = target.file(s);
        let workspace = note.and_then(|note| {
            s.workspace
                .as_ref()
                .filter(|ws| note.starts_with(&ws.root))
                .map(|ws| ws.root.as_path())
        });
        let Some(path) = LocalImage::resolve(&unescape(source), note, workspace) else {
            return false;
        };
        let Some(image) = images.load(path) else {
            return false;
        };
        if !image.is_ready() {
            return false;
        }

        let range = self.range(i);
        let label = range.start + 2..self.nodes[close].from;
        let alt = unescape(&self.src[label.clone()])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let key = format!("image-{}", range.start);
        let mut element = match image.intrinsic_size() {
            Some([w, h]) if w > 0.0 && h > 0.0 => {
                let element = el()
                    .key(key)
                    .pixels(image.pixels())
                    .w(w)
                    .max_w_full()
                    .aspect_ratio(w / h);
                if let Some(title) = self.child(i, "LinkTitle") {
                    element.help(unescape(
                        self.text(title).trim_matches(['"', '\'', '(', ')']),
                    ))
                } else {
                    element
                }
            }
            _ => text(if alt.is_empty() {
                "Image unavailable".to_owned()
            } else {
                alt.clone()
            })
            .key(key)
            .font(BODY)
            .color(color(self.theme.muted))
            .help("Could not load this image. Check the file path."),
        };
        if !alt.is_empty() {
            element = element.role("img").label(alt);
        }
        let at = label.start;
        if let Some(index) = target.note() {
            element = element.on_press(move |s: &mut State, tx: &mut Tx| {
                reveal_source(s, index, at, tx);
            });
        }
        if self.touched(&range) {
            self.marker(range.start..label.start, super::EM);
            self.marker(label.end..range.end, super::EM);
        } else {
            self.conceal(range.clone());
        }
        let child = col().items_start().child(element);
        let line = self.line_start(range.start)..self.line_end(range.end);
        let alone = self.src[line].trim().len() == range.len();
        let drawn = (
            "image",
            &self.src[range.clone()],
            image.intrinsic_size().map(|size| size.map(f32::to_bits)),
        );
        let widget = if alone && !self.touched(&range) {
            Widget::over(range.end, child, drawn)
        } else {
            Widget::below(range.end, child, drawn)
        };
        self.out.widgets.push(widget);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_destinations_produce_file_requests() {
        let note = Some(Path::new("/notes/folder/note.md"));
        let workspace = Some(Path::new("/notes"));
        for url in [
            "https://example.org/p.png",
            "HtTp://example.org/p.png",
            "//example.org/p.png",
            "%2F%2Fexample.org/p.png",
            "file://example.org/p.png",
            "file://localhost/p.png",
            "file:////example.org/p.png",
            "data:image/png;base64,abc",
            "a%00b.png",
        ] {
            assert!(LocalImage::resolve(url, note, workspace).is_none(), "{url}");
        }
        assert!(LocalImage::resolve("a.png", None, workspace).is_none());
        let resolved = LocalImage::resolve("a%20b.png", note, workspace).unwrap();
        assert_eq!(resolved.direct, Path::new("/notes/folder/a b.png"));
        assert_eq!(resolved.fallback, Some(("/notes".into(), "a b.png".into())));
        let resolved = LocalImage::resolve("file:///a%20b.png", None, None).unwrap();
        assert_eq!(resolved.direct, Path::new("/a b.png"));
        assert_eq!(resolved.fallback, None);
    }
}
