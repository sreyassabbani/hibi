//! Capture the sanitized document in WebKit and place it on paper with Core Graphics.
use std::ffi::{c_int, c_void};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use block2::RcBlock;
use objc2::{MainThreadMarker, MainThreadOnly, rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSData, NSError, NSLocale, NSPoint, NSRect, NSSize, NSString, NSURL};
use objc2_web_kit::{
    WKContentWorld, WKPDFConfiguration, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore,
};

const MARGIN: f64 = 54.0;
const MAX_PAGES: usize = 96;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MEASURE: &str = r#"(() => {
    const main = document.querySelector('main');
    const height = main.getBoundingClientRect().height;
    const bottoms = Array.from(main.children, e => e.getBoundingClientRect().bottom);
    const breaks = Array.from(main.querySelectorAll(':scope > .page-break'), e => e.getBoundingClientRect().top);
    return JSON.stringify([height, bottoms, breaks]);
})()"#;

pub(super) struct Print {
    view: Retained<WKWebView>,
    path: PathBuf,
    paper: NSSize,
    deadline: f64,
    work: Work,
}

enum Work {
    Load,
    Measure(Receiver<Result<String, String>>),
    Capture(Capture),
    Write(Receiver<Result<(), String>>),
}

struct Capture {
    rx: Receiver<Result<Vec<u8>, String>>,
    cuts: Vec<f64>,
    pages: Vec<Vec<u8>>,
    bytes: usize,
}

impl Print {
    pub fn start(path: PathBuf, html: &str, now: f64) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("Printing requires the macOS UI thread.")?;
        let country = NSLocale::currentLocale()
            .regionCode()
            .map(|s| s.to_string());
        let paper = if matches!(
            country.as_deref(),
            Some("US" | "CA" | "MX" | "PH" | "CL" | "CO" | "VE")
        ) {
            NSSize::new(612.0, 792.0)
        } else {
            NSSize::new(595.28, 841.89)
        };
        unsafe {
            let config = WKWebViewConfiguration::new(mtm);
            config
                .defaultWebpagePreferences()
                .setAllowsContentJavaScript(false);
            config.setWebsiteDataStore(&WKWebsiteDataStore::nonPersistentDataStore(mtm));
            let size = NSSize::new(paper.width - 2.0 * MARGIN, paper.height - 2.0 * MARGIN);
            let frame = NSRect::new(NSPoint::new(0.0, 0.0), size);
            let view =
                WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
            view.loadHTMLString_baseURL(&NSString::from_str(html), None)
                .ok_or("WebKit couldn’t load the print document.")?;
            Ok(Self {
                view,
                path,
                paper,
                deadline: now + 30.0,
                work: Work::Load,
            })
        }
    }

    pub fn poll(&mut self, now: f64) -> Option<Result<(), String>> {
        if now >= self.deadline && !matches!(self.work, Work::Write(_)) {
            return Some(Err("The print document took too long to prepare.".into()));
        }
        match &self.work {
            Work::Load if unsafe { self.view.isLoading() } => {}
            Work::Load => self.measure(),
            Work::Measure(rx) => match answer(rx)? {
                Ok(layout) => {
                    if let Err(error) = self.capture(&layout) {
                        return Some(Err(error));
                    }
                }
                Err(error) => return Some(Err(error)),
            },
            Work::Capture(capture) => {
                let bytes = match answer(&capture.rx)? {
                    Ok(bytes) => bytes,
                    Err(error) => return Some(Err(error)),
                };
                let Work::Capture(mut capture) = std::mem::replace(&mut self.work, Work::Load)
                else {
                    unreachable!()
                };
                capture.bytes += bytes.len();
                if capture.bytes > MAX_BYTES {
                    return Some(Err("The captured export exceeds 64 MiB.".into()));
                }
                capture.pages.push(bytes);
                let page = capture.pages.len();
                if page < capture.cuts.len() - 1 {
                    capture.rx = self.slice(capture.cuts[page], capture.cuts[page + 1]);
                    self.work = Work::Capture(capture);
                    return None;
                }
                let path = self.path.clone();
                let paper = self.paper;
                let (send, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = send.send(paginate(&capture.pages, paper, path));
                });
                self.work = Work::Write(rx);
            }
            Work::Write(rx) => return answer(rx),
        }
        None
    }

    fn measure(&mut self) {
        let (send, rx) = mpsc::channel();
        let mtm = self.view.mtm();
        let callback = RcBlock::new(move |result: *mut AnyObject, _: *mut NSError| {
            let measured = unsafe { result.as_ref() }
                .and_then(|value| value.downcast_ref::<NSString>())
                .map(ToString::to_string)
                .ok_or_else(|| "WebKit couldn’t measure the print document.".into());
            let _ = send.send(measured);
        });
        // Only this fixed measurement script runs in the isolated client world. Page JavaScript
        // and network subresources stay disabled.
        unsafe {
            self.view
                .evaluateJavaScript_inFrame_inContentWorld_completionHandler(
                    &NSString::from_str(MEASURE),
                    None,
                    &WKContentWorld::defaultClientWorld(mtm),
                    Some(&callback),
                );
        }
        self.work = Work::Measure(rx);
    }

    fn capture(&mut self, layout: &str) -> Result<(), String> {
        let (height, blocks, breaks): (f64, Vec<f64>, Vec<f64>) =
            serde_json::from_str(layout).map_err(|err| err.to_string())?;
        let height = height.ceil().max(1.0);
        let page = self.paper.height - 2.0 * MARGIN;
        let cuts = page_breaks(height, page, &blocks, &breaks)?;
        self.work = Work::Capture(Capture {
            rx: self.slice(cuts[0], cuts[1]),
            cuts,
            pages: Vec::new(),
            bytes: 0,
        });
        Ok(())
    }

    fn slice(&self, from: f64, to: f64) -> Receiver<Result<Vec<u8>, String>> {
        let (send, rx) = mpsc::channel();
        let callback = RcBlock::new(move |data: *mut NSData, _: *mut NSError| {
            let bytes = unsafe { data.as_ref() }
                .filter(|data| data.len() <= MAX_BYTES)
                .map(NSData::to_vec)
                .ok_or_else(|| "WebKit couldn’t capture the print document within 64 MiB.".into());
            let _ = send.send(bytes);
        });
        unsafe {
            let config = WKPDFConfiguration::new(self.view.mtm());
            config.setRect(NSRect::new(
                NSPoint::new(0.0, from),
                NSSize::new(self.paper.width - 2.0 * MARGIN, to - from),
            ));
            self.view
                .createPDFWithConfiguration_completionHandler(Some(&config), &callback);
        }
        rx
    }
}

fn answer<T>(rx: &Receiver<Result<T, String>>) -> Option<Result<T, String>> {
    match rx.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Disconnected) => Some(Err("The print worker stopped.".into())),
        Err(TryRecvError::Empty) => None,
    }
}

/// Where to cut a page `height` tall into sheets: at a forced break, or else after the last block
/// that ends in the bottom quarter of the sheet.
fn page_breaks(height: f64, page: f64, blocks: &[f64], forced: &[f64]) -> Result<Vec<f64>, String> {
    let mut cuts = vec![0.0];
    while *cuts.last().unwrap() < height {
        if cuts.len() > MAX_PAGES {
            return Err(format!("This export exceeds {MAX_PAGES} pages."));
        }
        let from = *cuts.last().unwrap();
        let end = from + page;
        let forced = forced
            .iter()
            .copied()
            .filter(|&y| y > from + 1.0 && y <= end && y < height)
            .min_by(f64::total_cmp);
        let cut = if let Some(forced) = forced {
            forced
        } else if end >= height {
            height
        } else {
            blocks
                .iter()
                .copied()
                .filter(|&y| y >= from + page * 0.75 && y <= end)
                .max_by(f64::total_cmp)
                .unwrap_or(end)
        };
        cuts.push(cut);
    }
    Ok(cuts)
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPDFDocumentCreateWithURL(url: *const NSURL) -> *mut c_void;
    fn CGPDFDocumentGetPage(doc: *mut c_void, page: usize) -> *mut c_void;
    fn CGPDFDocumentRelease(doc: *mut c_void);
    fn CGPDFContextCreateWithURL(
        url: *const NSURL,
        media_box: *const NSRect,
        info: *const c_void,
    ) -> *mut c_void;
    fn CGPDFContextClose(context: *mut c_void);
    fn CGContextRelease(context: *mut c_void);
    fn CGContextBeginPage(context: *mut c_void, media_box: *const NSRect);
    fn CGContextEndPage(context: *mut c_void);
    fn CGContextClipToRect(context: *mut c_void, rect: NSRect);
    fn CGContextTranslateCTM(context: *mut c_void, x: f64, y: f64);
    fn CGContextDrawPDFPage(context: *mut c_void, page: *mut c_void);
    fn CGPDFPageGetBoxRect(page: *mut c_void, kind: c_int) -> NSRect;
}

fn paginate(pages: &[Vec<u8>], paper: NSSize, path: PathBuf) -> Result<(), String> {
    let scratch = tempfile::tempdir().map_err(|err| err.to_string())?;
    let input = scratch.path().join("web.pdf");
    let output = scratch.path().join("note.pdf");
    let input_url = NSURL::fileURLWithPath(&NSString::from_str(&input.to_string_lossy()));
    let output_url = NSURL::fileURLWithPath(&NSString::from_str(&output.to_string_lossy()));
    let rect = NSRect::new(NSPoint::new(0.0, 0.0), paper);
    unsafe {
        let context = CGPDFContextCreateWithURL(&*output_url, &rect, std::ptr::null());
        if context.is_null() {
            return Err("Couldn’t start the output PDF.".into());
        }
        let result: Result<(), String> = pages.iter().try_for_each(|pdf| {
            std::fs::write(&input, pdf).map_err(|err| err.to_string())?;
            let doc = CGPDFDocumentCreateWithURL(&*input_url);
            if doc.is_null() {
                return Err("Couldn’t read a captured PDF page.".into());
            }
            let page = CGPDFDocumentGetPage(doc, 1);
            if page.is_null() {
                CGPDFDocumentRelease(doc);
                return Err("The PDF capture omitted a page.".into());
            }
            let source = CGPDFPageGetBoxRect(page, 0); // kCGPDFMediaBox
            CGContextBeginPage(context, &rect);
            CGContextClipToRect(
                context,
                NSRect::new(
                    NSPoint::new(MARGIN, paper.height - MARGIN - source.size.height),
                    source.size,
                ),
            );
            CGContextTranslateCTM(context, MARGIN, paper.height - MARGIN - source.size.height);
            CGContextDrawPDFPage(context, page);
            CGContextEndPage(context);
            CGPDFDocumentRelease(doc);
            Ok(())
        });
        CGPDFContextClose(context);
        CGContextRelease(context);
        result?;
    }
    let bytes = std::fs::read(output).map_err(|err| err.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("The paginated export exceeds 64 MiB.".into());
    }
    hibi_workspace::write_atomic_bytes(&path, &bytes).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::page_breaks;

    #[test]
    fn a_forced_break_starts_a_sheet_however_short_the_last_one() {
        assert_eq!(
            page_breaks(250.0, 100.0, &[], &[30.0, 90.0]).unwrap(),
            [0.0, 30.0, 90.0, 190.0, 250.0]
        );
        assert_eq!(
            page_breaks(150.0, 100.0, &[80.0], &[]).unwrap(),
            [0.0, 80.0, 150.0]
        );
    }
}
