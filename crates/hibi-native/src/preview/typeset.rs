//! LaTeX math and Typst in the preview. Worker threads typeset, so typing never waits for them;
//! until a drawing arrives the note shows its source.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use hibi_theme::{Rgba8, metrics, type_scale};
use hibi_typeset::{Drawing, Project, Rgb, Snippet, Style};
use hibi_workspace::tools::{self, Tool};
use rune::image::PdfPreview;
use rune::{
    El, Family, InlineImage, Pixels, Span, TextEdit, TextStyle, Tx, Waker, col, el, row, text,
    text_input,
};

use super::{Ctx, EM, Preview, Widget, heading_level, reveal_source};
use crate::session::{Origin, State};
use crate::{BODY, UI, color};

/// Drawings kept beyond those on screen, so scrolling and undo don't typeset again.
const KEPT: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Engine {
    Typst,
    Latex,
    Pandoc,
}

impl Engine {
    pub fn for_title(title: &str) -> Option<Self> {
        let (_, ext) = title.rsplit_once('.')?;
        if ext.eq_ignore_ascii_case("typ") {
            Some(Self::Typst)
        } else if ext.eq_ignore_ascii_case("tex") {
            Some(Self::Latex)
        } else if hibi_workspace::markup_reader(title).is_some() {
            Some(Self::Pandoc)
        } else {
            None
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Typst => "Typst",
            Self::Latex => "Tectonic",
            Self::Pandoc => "Pandoc",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            Self::Typst => "typst",
            Self::Latex => "tectonic",
            Self::Pandoc => "pandoc",
        }
    }

    /// The built-in syntax highlighter language for the document's source pane.
    pub fn syntax_lang(self) -> Option<&'static str> {
        match self {
            Self::Typst => Some("typst"),
            Self::Latex => Some("latex"),
            Self::Pandoc => None,
        }
    }

    pub fn pref(self, prefs: &mut crate::prefs::Prefs) -> &mut Option<PathBuf> {
        match self {
            Self::Typst => &mut prefs.typst,
            Self::Latex => &mut prefs.tectonic,
            Self::Pandoc => &mut prefs.pandoc,
        }
    }

    pub fn chosen(self, prefs: &crate::prefs::Prefs) -> Option<&Path> {
        match self {
            Self::Typst => prefs.typst.as_deref(),
            Self::Latex => prefs.tectonic.as_deref(),
            Self::Pandoc => prefs.pandoc.as_deref(),
        }
    }
}

fn latex_pages(
    program: &Path,
    source: &str,
    project: &Project,
    moot: &dyn Fn() -> bool,
) -> Result<Vec<Drawing>, String> {
    let bytes =
        hibi_typeset::latex_pdf(program, source, project, PdfPreview::MAX_INPUT_BYTES, moot)?;
    pdf_pages(bytes, moot)
}

fn pdf_pages(bytes: Vec<u8>, moot: &dyn Fn() -> bool) -> Result<Vec<Drawing>, String> {
    let document = PdfPreview::open(bytes.into()).map_err(|err| err.to_string())?;
    let count = document.page_count();
    if count > hibi_typeset::MAX_PAGES {
        return Err(format!(
            "Previews support up to {} pages.",
            hibi_typeset::MAX_PAGES
        ));
    }
    // Keep the sequence within a fixed pixel budget, scaling down long documents.
    let edge = (24_000_000.0 / count as f64).sqrt().min(1684.0) as u32;
    (0..count)
        .map(|index| {
            if moot() {
                return Err(String::new());
            }
            let image = document
                .rasterize(index, edge)
                .map_err(|err| err.to_string())?;
            Ok(Drawing {
                rgba: image.rgba,
                pixels: [image.width, image.height],
                width: image.width as f32 / 2.0,
                ascent: image.height as f32 / 2.0,
                descent: 0.0,
            })
        })
        .collect()
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Job {
    Math {
        latex: String,
        style: Style,
        /// Tenths of a point.
        size: u32,
        ink: Rgb,
    },
    External {
        engine: Engine,
        source: String,
        snippet: Option<Snippet>,
        project: Project,
        /// The compiler to run.
        program: PathBuf,
        /// Counts changes to the files a document may import.
        revision: u64,
    },
}

impl Job {
    fn run(
        &self,
        watcher: &mut Option<hibi_typeset::TypstWatch>,
        moot: &dyn Fn() -> bool,
    ) -> Result<Rendered, String> {
        let drawings = match self {
            Self::Math {
                latex,
                style,
                size,
                ink,
            } => hibi_typeset::formula(latex, *style, *size as f32 / 10.0, *ink).map(|d| vec![d]),
            Self::External {
                engine,
                source,
                snippet,
                project,
                program,
                revision,
            } => match engine {
                Engine::Typst if snippet.is_none() => {
                    let reusable = watcher
                        .as_ref()
                        .is_some_and(|w| w.alive() && w.matches(program, project, *revision));
                    if !reusable {
                        *watcher =
                            hibi_typeset::TypstWatch::start(program, source, project, *revision)
                                .ok();
                    }
                    let result = watcher
                        .as_mut()
                        .map(|watcher| watcher.compile(source, PdfPreview::MAX_INPUT_BYTES, moot));
                    match result {
                        Some(Ok(pdf)) => pdf_pages(pdf, moot),
                        Some(Err(err))
                            if !matches!(
                                err.as_str(),
                                "Typst watcher exited." | "Typst watcher timed out."
                            ) =>
                        {
                            Err(err)
                        }
                        _ => {
                            *watcher = None;
                            hibi_typeset::typst(program, source, false, project, moot)
                        }
                    }
                }
                Engine::Typst => snippet
                    .expect("Typst snippet job")
                    .draw(program, source, project, moot),
                Engine::Latex => latex_pages(program, source, project, moot),
                Engine::Pandoc => {
                    let reader = hibi_workspace::markup_reader(&project.entry)
                        .ok_or("There is no Pandoc reader for this document.")?;
                    let markdown = hibi_typeset::pandoc_markdown(program, reader, source, moot)?;
                    let nodes = hibi_lezer_md::Parser::new()
                        .and_then(|parser| parser.parse(&markdown))
                        .map_err(|err| err.to_string())?;
                    return Ok(Rendered::Markup(markdown, nodes));
                }
            },
        }?;
        Ok(Rendered::Drawings(drawings))
    }

    /// Whether `other` draws the same source, perhaps from older imports.
    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::External {
                    engine: e,
                    source: a,
                    snippet: x,
                    project: p,
                    ..
                },
                Self::External {
                    engine: f,
                    source: b,
                    snippet: y,
                    project: q,
                    ..
                },
            ) => e == f && a == b && x == y && p == q,
            _ => self == other,
        }
    }

    fn document(&self) -> Option<&Project> {
        match self {
            Self::External {
                snippet: None,
                project,
                ..
            } => Some(project),
            _ => None,
        }
    }
}

/// A drawing ready for the screen. Sizes are in points.
#[derive(Clone)]
pub struct Sheet {
    pub pixels: Pixels,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

impl Sheet {
    pub fn height(&self) -> f32 {
        self.ascent + self.descent
    }
}

#[derive(Clone)]
pub enum Status {
    Pending,
    Ready(Rc<[Sheet]>),
    Markup(Rc<Converted>),
    Failed(Rc<str>),
}

enum Rendered {
    Drawings(Vec<Drawing>),
    Markup(String, Vec<hibi_lezer_md::Span>),
}

pub struct Converted {
    edit: TextEdit,
    nodes: Vec<hibi_lezer_md::Span>,
}

type Output = Option<Result<Rendered, String>>;

/// A request stays current until a newer preview of the same document is queued.
struct Request {
    job: Job,
    version: Option<(Arc<AtomicU64>, u64)>,
}

impl Request {
    fn obsolete(&self) -> bool {
        self.version
            .as_ref()
            .is_some_and(|(latest, version)| latest.load(Ordering::Relaxed) != *version)
    }
}

struct Worker {
    math: Sender<Option<Request>>,
    /// External compilers can download packages while math jobs continue.
    external: Sender<Option<Request>>,
    results: Receiver<(Job, Output)>,
    stopping: Arc<AtomicBool>,
    external_thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        let _ = self.math.send(None);
        let _ = self.external.send(None);
        if let Some(thread) = self.external_thread.take() {
            let _ = thread.join();
        }
    }
}

fn work(
    queue: &Receiver<Option<Request>>,
    send: &Sender<(Job, Output)>,
    wake: &Waker,
    stopping: &AtomicBool,
) {
    let mut watcher: Option<hibi_typeset::TypstWatch> = None;
    while !stopping.load(Ordering::Relaxed) {
        let request = match queue.recv_timeout(std::time::Duration::from_secs(30)) {
            Ok(Some(request)) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                watcher = None;
                continue;
            }
            Ok(None) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let moot = || stopping.load(Ordering::Relaxed) || request.obsolete();
        let output = (!moot())
            .then(|| request.job.run(&mut watcher, &moot))
            .filter(|_| !moot());
        if send.send((request.job, output)).is_err() {
            return;
        }
        wake();
    }
}

type ProgramKey = (Engine, Option<PathBuf>, Option<PathBuf>);
type ProgramCache = RefCell<HashMap<ProgramKey, Option<Tool>>>;

#[derive(Default)]
pub struct Typesetter {
    worker: Option<Worker>,
    versions: RefCell<HashMap<Project, Arc<AtomicU64>>>,
    entries: RefCell<HashMap<Job, (Status, u64)>>,
    revision: std::cell::Cell<u64>,
    /// Where each compiler was found for each folder asked about.
    programs: ProgramCache,
    /// Counts the previews built, to tell which drawings are still in use.
    turn: std::cell::Cell<u64>,
    /// The last pages of the documents on screen, shown while the next version compiles.
    pages: RefCell<Vec<(Project, Rc<[Sheet]>)>>,
}

impl Typesetter {
    pub fn attach_waker(&mut self, wake: Waker) {
        let (send, results) = mpsc::channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let spawn = || {
            let (jobs, queue) = mpsc::channel();
            let (send, wake, stopping) = (send.clone(), wake.clone(), Arc::clone(&stopping));
            let thread = std::thread::spawn(move || work(&queue, &send, &wake, &stopping));
            (jobs, thread)
        };
        let (math, _) = spawn();
        let (external, thread) = spawn();
        self.worker = Some(Worker {
            math,
            external,
            results,
            stopping,
            external_thread: Some(thread),
        });
    }

    pub fn stop(&mut self) {
        self.worker = None;
    }

    /// A file that a Typst document might import changed, so documents compile again.
    pub fn files_changed(&self, changed: &BTreeSet<PathBuf>) {
        let matters = changed.iter().any(|path| {
            let kind = path.extension().unwrap_or_default().to_ascii_lowercase();
            kind != "md" && kind != "markdown"
        });
        if matters {
            self.revision.set(self.revision.get() + 1);
        }
    }

    /// Forgets where Typst was found, because settings or the workspace changed.
    pub fn look_again(&self) {
        self.programs.borrow_mut().clear();
    }

    /// Takes in finished drawings. Returns whether any arrived.
    pub fn receive(&mut self) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };
        let entries = self.entries.get_mut();
        let mut arrived = false;
        let mut converted = false;
        for (job, output) in worker.results.try_iter() {
            arrived = true;
            let status = match output {
                None => {
                    entries.remove(&job);
                    continue;
                }
                Some(Err(err)) => Status::Failed(err.into()),
                Some(Ok(Rendered::Markup(markdown, nodes))) => {
                    converted = true;
                    // Only the latest markup preview per document needs to stay in memory.
                    entries.retain(|old, (status, _)| {
                        !matches!(status, Status::Markup(_)) || old.document() != job.document()
                    });
                    Status::Markup(Rc::new(Converted {
                        edit: TextEdit::new(&markdown),
                        nodes,
                    }))
                }
                Some(Ok(Rendered::Drawings(drawings))) => Status::Ready(
                    drawings
                        .into_iter()
                        .map(|d| Sheet {
                            pixels: Pixels::from_rgba(d.pixels[0], d.pixels[1], d.rgba),
                            width: d.width,
                            ascent: d.ascent,
                            descent: d.descent,
                        })
                        .collect(),
                ),
            };
            entries.insert(job, (status, self.turn.get()));
        }
        if converted {
            let mut newest: Vec<_> = entries
                .iter()
                .filter(|(_, (status, _))| matches!(status, Status::Markup(_)))
                .map(|(job, (_, used))| (job.clone(), *used))
                .collect();
            if newest.len() > 4 {
                newest.sort_unstable_by_key(|(_, used)| *used);
                let remove = newest.len() - 4;
                for (old, _) in newest.into_iter().take(remove) {
                    entries.remove(&old);
                }
            }
        }
        arrived
    }

    /// Starts a new preview, letting go of drawings that no recent one used.
    pub fn begin(&self) {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let mut entries = self.entries.borrow_mut();
        if entries.len() > KEPT {
            let mut used: Vec<u64> = entries.values().map(|(_, used)| *used).collect();
            used.sort_unstable();
            let oldest = used[entries.len() - KEPT].min(turn - 1);
            entries.retain(|_, (_, used)| *used >= oldest);
        }
    }

    pub fn get(&self, job: Job) -> Status {
        let mut entries = self.entries.borrow_mut();
        if let Some((status, used)) = entries.get_mut(&job) {
            *used = self.turn.get();
            return status.clone();
        }
        // Keep showing the last drawing of this source while its imports are read again.
        let before = entries
            .iter()
            .filter(|(old, _)| old.same_source(&job))
            .find(|(_, (status, _))| matches!(status, Status::Ready(_) | Status::Markup(_)))
            .map(|(_, (status, _))| status.clone());
        let Some(worker) = &self.worker else {
            return Status::Pending;
        };
        let queue = match &job {
            Job::Math { .. } => &worker.math,
            Job::External { .. } => &worker.external,
        };
        let status = before.unwrap_or(Status::Pending);
        if queue.send(Some(self.request(job.clone()))).is_ok() {
            entries.insert(job, (status.clone(), self.turn.get()));
        }
        status
    }

    fn request(&self, job: Job) -> Request {
        let version = job.document().map(|project| {
            let mut versions = self.versions.borrow_mut();
            versions.retain(|_, latest| Arc::strong_count(latest) > 1);
            let latest = versions.entry(project.clone()).or_default().clone();
            let version = latest.fetch_add(1, Ordering::Relaxed) + 1;
            (latest, version)
        });
        Request { job, version }
    }

    fn last_markup(&self, project: &Project) -> Option<Rc<Converted>> {
        self.entries
            .borrow()
            .iter()
            .find_map(|(job, (status, _))| match status {
                Status::Markup(doc) if job.document() == Some(project) => Some(doc.clone()),
                _ => None,
            })
    }
}

fn rgb(c: Rgba8) -> Rgb {
    [c.r, c.g, c.b]
}

/// The folder a note's Typst reads from: the workspace, or for a note opened on its own the
/// project around it, or its own folder.
fn root(s: &State, path: &Path) -> Option<PathBuf> {
    if let Some(root) = s.workspace_for_file(path) {
        return Some(root.to_owned());
    }
    let folder = path.parent()?;
    let marks = [".git", ".devenv", "devenv.nix", "flake.nix", "typst.toml"];
    let home = std::env::home_dir();
    let project = folder
        .ancestors()
        .take_while(|dir| Some(*dir) != home.as_deref())
        .find(|dir| marks.iter().any(|mark| dir.join(mark).exists()));
    Some(project.unwrap_or(folder).to_owned())
}

pub(crate) fn project(s: &State, index: usize) -> Project {
    let Origin::File(path) = &s.notes[index].origin else {
        return Project::default();
    };
    project_for(s, Some(path))
}

pub(crate) fn project_for(s: &State, path: Option<&Path>) -> Project {
    let Some(path) = path else {
        return Project::default();
    };
    let root = root(s, path);
    let entry = root.as_ref().and_then(|root| path.strip_prefix(root).ok());
    Project {
        entry: entry.map_or_else(String::new, |rel| rel.to_string_lossy().into_owned()),
        root,
    }
}

/// The compiler for a note, or for the open workspace without one.
pub fn compiler(s: &State, index: Option<usize>, engine: Engine) -> Option<Tool> {
    let file = index
        .map(|i| &s.notes[i].origin)
        .and_then(|origin| match origin {
            Origin::File(path) => Some(path.as_path()),
            _ => None,
        });
    compiler_for(s, file, engine)
}

pub(crate) fn compiler_for(s: &State, file: Option<&Path>, engine: Engine) -> Option<Tool> {
    let workspace = s.workspace.as_ref().map(|ws| ws.root.clone());
    let (folder, root) = match file {
        Some(path) => (path.parent().map(Path::to_owned), root(s, path)),
        None => (workspace.clone(), workspace),
    };
    compiler_at(s, engine, folder, root)
}

pub(crate) fn workspace_compiler(s: &State, root: &Path, engine: Engine) -> Option<Tool> {
    compiler_at(s, engine, Some(root.to_owned()), Some(root.to_owned()))
}

fn compiler_at(
    s: &State,
    engine: Engine,
    folder: Option<PathBuf>,
    root: Option<PathBuf>,
) -> Option<Tool> {
    let key = (engine, folder, root);
    if let Some(found) = s.typeset.programs.borrow().get(&key) {
        return found.clone();
    }
    let ws_override = key
        .2
        .as_deref()
        .map(|dir| s.ui.prefs.workspace_prefs(dir))
        .and_then(|wp| match engine {
            Engine::Typst => wp.typst,
            Engine::Latex => wp.tectonic,
            Engine::Pandoc => None,
        });
    let chosen = ws_override
        .as_deref()
        .or_else(|| engine.chosen(&s.ui.prefs));
    let found = tools::find(engine.command(), chosen, key.1.as_deref(), key.2.as_deref());
    s.typeset.programs.borrow_mut().insert(key, found.clone());
    found
}

pub(crate) fn open_setup(s: &mut State, _: &mut Tx) {
    s.ui.open = true;
    s.ui.section = crate::settings::Section::Dependencies;
}

/// Says that there is no compiler, with a way to set one up.
fn setup(key: String, engine: Engine, theme: &hibi_theme::Colors) -> El {
    let label = engine.label();
    let button = format!("Set up {label}");
    col()
        .key(key)
        .w_full()
        .gap(metrics::SPACE_2)
        .padding(metrics::SPACE_4)
        .radius(metrics::RADIUS_CONTROL)
        .fill(color(theme.surface))
        .border(1.0, color(theme.border))
        .items_start()
        .child(
            text(format!("{label} isn’t set up"))
                .font(TextStyle {
                    weight: 500.0,
                    ..UI
                })
                .color(color(theme.ink)),
        )
        .child(
            text(format!(
                "Install {label} or choose where it is in Settings."
            ))
            .font(UI)
            .color(color(theme.muted))
            .wrap(),
        )
        .child(
            row()
                .key(format!("set-up-{}", engine.command()))
                .role("button")
                .label(button.clone())
                .focusable(true)
                .h(metrics::CONTROL_HEIGHT)
                .px(metrics::SPACE_3)
                .center_y()
                .radius(metrics::RADIUS_CONTROL)
                .border(1.0, color(theme.border))
                .fill(color(theme.background))
                .hover_fill(color(theme.active))
                .on_press(open_setup)
                .child(text(button).font(UI).color(color(theme.ink))),
        )
}

fn picture(sheet: &Sheet, label: &str) -> El {
    el().pixels(&sheet.pixels)
        .w(sheet.width)
        .max_w_full()
        .aspect_ratio(sheet.width / sheet.height())
        .role("img")
        .label(label.to_owned())
}

fn problem(message: &str, ctx: &Ctx<'_>) -> El {
    text(message.to_owned())
        .font(
            TextStyle::new(type_scale::SM, 400.0)
                .family(Family::Named(type_scale::FONT_MONO))
                .lh(18.0),
        )
        .color(color(ctx.theme.status_danger))
        .wrap()
}

/// What one line of a note with inline math shows: text with formulas standing in it.
struct Formula {
    range: Range<usize>,
    sheet: Sheet,
}

impl Ctx<'_> {
    fn latex_source(&mut self, range: Range<usize>) {
        self.style(Span::new(range.start, range.end).mono());
        self.highlight_code("latex", range);
    }

    pub(super) fn block_math_source(&mut self, i: usize, lang: &str) {
        for &child in &self.kids[i] {
            let range = self.range(child);
            match self.kind(child) {
                "MathText" => {
                    self.style(Span::new(range.start, range.end).mono());
                    self.highlight_code(lang, range);
                }
                "MathMark" => {
                    self.style(
                        Span::new(range.start, range.end)
                            .mono()
                            .color(color(self.theme.muted)),
                    );
                }
                _ => {}
            }
        }
    }

    fn math_job(&self, latex: &str, style: Style, size: f32) -> Job {
        Job::Math {
            latex: latex.trim().to_owned(),
            style,
            size: (size * 10.0).round() as u32,
            ink: rgb(self.theme.ink),
        }
    }

    /// A `$$` block, centered on its own line as KaTeX's display math is.
    pub(super) fn block_math(
        &mut self,
        i: usize,
        s: &State,
        target: super::Target<'_>,
        typst: bool,
    ) -> bool {
        let range = self.range(i);
        let latex: String = self.kids[i]
            .iter()
            .filter(|&&k| self.kind(k) == "MathText")
            .map(|&k| self.text(k))
            .collect();
        if latex.trim().is_empty() {
            return false;
        }
        let at = self.kids[i]
            .iter()
            .find(|&&k| self.kind(k) == "MathText")
            .map_or(range.start, |&k| self.range(k).start);
        if typst {
            return self.typst_snippet(s, target, range, at, latex, true);
        }
        let status = s.typeset.get(self.math_job(&latex, Style::Display, EM));
        match status {
            Status::Ready(sheets) if !self.touched(&range) => {
                let mut drawn = row()
                    .key(format!("math-{}", range.start))
                    .w_full()
                    .py(metrics::SPACE_2)
                    .justify_center()
                    .scroll_x()
                    .children(sheets.iter().map(|sheet| {
                        // A wide formula scrolls instead of shrinking.
                        picture(sheet, &latex).max_w(f32::MAX).shrink_by(0.0)
                    }));
                if let Some(index) = target.note() {
                    drawn = drawn.on_press(move |s: &mut State, tx: &mut Tx| {
                        reveal_source(s, index, at, tx)
                    });
                }
                self.conceal(range.clone());
                let name = ("math", &self.src[range.clone()]);
                self.out.widgets.push(Widget::over(range.end, drawn, name));
                true
            }
            Status::Failed(err) => {
                let note = problem(&err, self).key(format!("math-error-{}", range.start));
                self.out
                    .widgets
                    .push(Widget::below(range.end, note, ("math error", &latex)));
                false
            }
            _ => false,
        }
    }

    /// An explicit Typst fence always uses Typst.
    pub(super) fn typst_block(&mut self, i: usize, s: &State, target: super::Target<'_>) -> bool {
        let range = self.range(i);
        let typst = self.child(i, "CodeInfo").is_some_and(|info| {
            let info = self.text(info).split_whitespace().next();
            info.is_some_and(|lang| lang.eq_ignore_ascii_case("typst") || lang == "typ")
        });
        let closed = self.kids[i]
            .iter()
            .filter(|&&k| self.kind(k) == "CodeMark")
            .count()
            == 2;
        if !typst || !closed {
            return false;
        }
        let source: String = self.kids[i]
            .iter()
            .filter(|&&k| self.kind(k) == "CodeText")
            .map(|&k| self.text(k))
            .collect();
        let at = self
            .child(i, "CodeText")
            .map_or(range.start, |k| self.range(k).start);
        self.typst_snippet(s, target, range, at, source, false)
    }

    fn typst_snippet(
        &mut self,
        s: &State,
        target: super::Target<'_>,
        range: Range<usize>,
        at: usize,
        source: String,
        math: bool,
    ) -> bool {
        let file = target.file(s);
        let Some(tool) = compiler_for(s, file, Engine::Typst) else {
            let note = setup(
                format!("typst-setup-{}", range.start),
                Engine::Typst,
                self.theme,
            );
            self.out
                .widgets
                .push(Widget::below(range.end, note, "typst setup"));
            return false;
        };
        let status = s.typeset.get(Job::External {
            engine: Engine::Typst,
            source: source.clone(),
            snippet: Some(Snippet {
                math,
                ink: rgb(self.theme.ink),
                size: EM as u32,
            }),
            project: if math {
                Project::default()
            } else {
                project_for(s, file)
            },
            program: tool.path,
            revision: s.typeset.revision.get(),
        });
        match status {
            Status::Ready(sheets) if !self.touched(&range) && !sheets.is_empty() => {
                let mut drawn = col()
                    .key(format!("typst-{}", range.start))
                    .w_full()
                    .gap(metrics::SPACE_1)
                    .children(sheets.iter().map(|sheet| {
                        row()
                            .w_full()
                            .scroll_x()
                            .child(picture(sheet, &source).max_w(f32::MAX).shrink_by(0.0))
                    }));
                if let Some(index) = target.note() {
                    drawn = drawn.on_press(move |s: &mut State, tx: &mut Tx| {
                        reveal_source(s, index, at, tx)
                    });
                }
                self.conceal(range.clone());
                let name = ("typst", &self.src[range.clone()]);
                self.out.widgets.push(Widget::over(range.end, drawn, name));
                true
            }
            Status::Failed(err) => {
                let note = problem(&err, self).key(format!("typst-error-{}", range.start));
                self.out
                    .widgets
                    .push(Widget::below(range.end, note, ("typst error", &source)));
                false
            }
            _ => false,
        }
    }

    /// Draws paragraphs and headings that hold `$…$` with the formulas in place. A text field
    /// can't hold pictures, so such a block becomes static text with the decorations the field
    /// would have had, until a click or the caret brings back its source.
    pub(super) fn inline_math(&mut self, s: &State, target: super::Target<'_>) {
        let blocks: Vec<usize> = (0..self.nodes.len())
            .filter(|&i| {
                matches!(self.kind(i), "Paragraph" | "Task")
                    || heading_level(self.kind(i)).is_some()
            })
            .collect();
        for block in blocks {
            let end = self.range(block).end;
            let math: Vec<usize> = (block + 1..self.nodes.len())
                .take_while(|&k| self.nodes[k].from < end)
                .filter(|&k| matches!(self.kind(k), "InlineMath" | "InlineMathLines"))
                .collect();
            if math.is_empty() {
                continue;
            }
            let size = self.size(block);
            let lines = self.line_start(self.range(block).start)..self.line_end(end);
            let revealed = self.touched(&lines);
            let mut formulas = Vec::new();
            for k in math {
                let range = self.range(k);
                let raw = self.text(k);
                let (latex, style) = match raw.strip_prefix("$$").and_then(|r| r.strip_suffix("$$"))
                {
                    Some(latex) => (latex, Style::Display),
                    None => (&raw[1..raw.len() - 1], Style::Inline),
                };
                match s.typeset.get(self.math_job(latex, style, size)) {
                    Status::Ready(sheets) if !revealed && !raw.contains('\n') => {
                        formulas.push(Formula {
                            range,
                            sheet: sheets[0].clone(),
                        })
                    }
                    Status::Failed(_) => {
                        let mark = if style == Style::Display { 2 } else { 1 };
                        let start = range.start;
                        self.latex_source(range);
                        self.style(
                            Span::new(start, start + mark).color(color(self.theme.status_danger)),
                        );
                    }
                    _ => self.latex_source(range),
                }
            }
            if formulas.is_empty() {
                continue;
            }
            self.set_line(lines, formulas, target);
        }
    }

    fn set_line(&mut self, lines: Range<usize>, formulas: Vec<Formula>, target: super::Target<'_>) {
        // Far from view a measured line is only space, and copying its decorations would
        // read all of the note's.
        if self.space_over(lines.end, ("math line", &self.src[lines.clone()])) {
            self.conceal(lines);
            return;
        }
        let inside = |r: &Range<usize>| lines.start <= r.start && r.end <= lines.end;
        let local = |r: &Range<usize>| r.start - lines.start..r.end - lines.start;
        let out = &self.out;
        let concealed: Vec<_> = out
            .concealed
            .iter()
            .filter(|r| inside(r))
            .map(local)
            .collect();
        let replaced: Vec<_> = out
            .replacements
            .iter()
            .filter(|(r, _)| inside(r))
            .map(|(r, with)| (local(r), with.clone()))
            .collect();
        let styles: Vec<_> = out
            .styles
            .iter()
            .filter(|span| inside(&(span.start as usize..span.end as usize)))
            .map(|span| {
                let mut span = span.clone();
                span.start -= lines.start as u32;
                span.end -= lines.start as u32;
                span
            })
            .collect();
        let strikes: Vec<_> = out
            .strikes
            .iter()
            .filter(|(a, b, _)| inside(&(*a..*b)))
            .map(|(a, b, ink)| (a - lines.start, b - lines.start, *ink))
            .collect();
        let number = self.line_number(lines.start);
        let indent = self.out.indents.iter().find(|(line, _)| *line == number);
        let indent: Vec<_> = indent.map(|(_, layout)| *layout).into_iter().collect();
        let key = format!("math-line-{}", lines.start);
        let mut shown = text(self.src[lines.clone()].to_owned())
            .key(key.clone())
            .font(BODY)
            .color(color(self.theme.ink))
            .w_full()
            .wrap()
            .conceal(concealed)
            .replace_ranges(replaced)
            .spans(styles)
            .strikes(strikes)
            .line_layouts(indent);
        for Formula { range, sheet } in formulas {
            let image = InlineImage::new(sheet.pixels, sheet.width, sheet.ascent, sheet.descent);
            shown = shown.inline_image(local(&range), image);
        }
        let at = lines.start;
        let name = ("math line", &self.src[lines.clone()]);
        let shown = if let Some(index) = target.note() {
            shown.on_press(move |s: &mut State, tx: &mut Tx| {
                let end = s.notes[index].edit.text[at..].find('\n');
                let end = end.map_or(s.notes[index].edit.text.len(), |n| at + n);
                reveal_source(s, index, end, tx);
            })
        } else if self
            .chosen_line
            .as_ref()
            .is_some_and(|c| c.start < lines.end && c.end >= lines.start)
        {
            col().w_full().fill(color(self.theme.active)).child(shown)
        } else {
            shown
        };
        let widget = Widget::over(lines.end, shown, name);
        self.conceal(lines);
        self.out.widgets.push(widget);
    }

    /// Submits math and Typst jobs for `nodes` without building any widgets, so a neighbor
    /// excerpt's formulas are ready before the user selects it.
    pub(super) fn warm_typeset(&self, s: &State, file: Option<&Path>, typst_math: bool) {
        for i in 0..self.nodes.len() {
            match self.kind(i) {
                "BlockMath" => {
                    let latex: String = self.kids[i]
                        .iter()
                        .filter(|&&k| self.kind(k) == "MathText")
                        .map(|&k| self.text(k))
                        .collect();
                    if latex.trim().is_empty() {
                        continue;
                    }
                    if typst_math {
                        if let Some(tool) = compiler_for(s, file, Engine::Typst) {
                            let _ = s.typeset.get(Job::External {
                                engine: Engine::Typst,
                                source: latex,
                                snippet: Some(Snippet {
                                    math: true,
                                    ink: rgb(self.theme.ink),
                                    size: EM as u32,
                                }),
                                project: Project::default(),
                                program: tool.path,
                                revision: s.typeset.revision.get(),
                            });
                        }
                    } else {
                        let _ = s.typeset.get(self.math_job(&latex, Style::Display, EM));
                    }
                }
                "InlineMath" | "InlineMathLines" => {
                    let raw = self.text(i);
                    if raw.contains('\n') {
                        continue;
                    }
                    let (latex, style) =
                        match raw.strip_prefix("$$").and_then(|r| r.strip_suffix("$$")) {
                            Some(latex) => (latex, Style::Display),
                            None if raw.len() >= 2 => (&raw[1..raw.len() - 1], Style::Inline),
                            None => continue,
                        };
                    let _ = s.typeset.get(self.math_job(latex, style, self.size(i)));
                }
                "FencedCode" => {
                    let typst = self.child(i, "CodeInfo").is_some_and(|info| {
                        let info = self.text(info).split_whitespace().next();
                        info.is_some_and(|lang| lang.eq_ignore_ascii_case("typst") || lang == "typ")
                    });
                    let closed = self.kids[i]
                        .iter()
                        .filter(|&&k| self.kind(k) == "CodeMark")
                        .count()
                        == 2;
                    if !typst || !closed {
                        continue;
                    }
                    let Some(tool) = compiler_for(s, file, Engine::Typst) else {
                        continue;
                    };
                    let source: String = self.kids[i]
                        .iter()
                        .filter(|&&k| self.kind(k) == "CodeText")
                        .map(|&k| self.text(k))
                        .collect();
                    let _ = s.typeset.get(Job::External {
                        engine: Engine::Typst,
                        source,
                        snippet: Some(Snippet {
                            math: false,
                            ink: rgb(self.theme.ink),
                            size: EM as u32,
                        }),
                        project: project_for(s, file),
                        program: tool.path,
                        revision: s.typeset.revision.get(),
                    });
                }
                _ => {}
            }
        }
    }
}

/// Typeset pages in the formatted pane. The source pane edits the document.
pub fn pages(s: &State, index: usize, engine: Engine, theme: &hibi_theme::Colors) -> El {
    let key = engine.command();
    let Some(tool) = compiler(s, Some(index), engine) else {
        return setup(format!("{key}-setup"), engine, theme);
    };
    let project = project(s, index);
    let status = s.typeset.get(Job::External {
        engine,
        source: s.notes[index].edit.text.clone(),
        snippet: None,
        project: project.clone(),
        program: tool.path,
        revision: s.typeset.revision.get(),
    });
    let markup = engine == Engine::Pandoc;
    let converted = match &status {
        Status::Markup(doc) => Some(doc.clone()),
        Status::Pending if markup => s.typeset.last_markup(&project),
        _ => None,
    };
    if let Some(doc) = converted {
        return Preview::new(&doc.edit.text, &doc.nodes, usize::MAX..usize::MAX, theme).decorate(
            text_input(&doc.edit, BODY)
                .key("pandoc-preview")
                .read_only(true)
                .color(color(theme.ink))
                .w_full(),
            theme,
        );
    }
    let mut last = s.typeset.pages.borrow_mut();
    if let Status::Ready(sheets) = &status {
        last.retain(|(of, _)| *of != project);
        last.push((project.clone(), sheets.clone()));
        // A split shows two documents at most.
        if last.len() > 2 {
            last.remove(0);
        }
    }
    let sheets = last.iter().find(|(of, _)| *of == project && !markup);
    if sheets.is_none() && matches!(status, Status::Pending) {
        return text(if markup {
            "Converting…"
        } else {
            "Typesetting…"
        })
        .key(format!("{key}-progress"))
        .role("status")
        .font(UI)
        .color(color(theme.muted));
    }
    let mut view = col()
        .key(format!("{key}-pages"))
        .w_full()
        .gap(metrics::SPACE_4);
    if let Status::Failed(err) = &status {
        view = view.child(
            col()
                .key(format!("{key}-error"))
                .role("alert")
                .w_full()
                .padding(metrics::SPACE_3)
                .radius(metrics::RADIUS_CONTROL)
                .fill(color(theme.surface))
                .border(1.0, color(theme.status_danger))
                .child(
                    text(err.to_string())
                        .font(BODY)
                        .color(color(theme.ink))
                        .wrap(),
                ),
        );
    }
    for (i, sheet) in sheets
        .iter()
        .flat_map(|(_, sheets)| sheets.iter().enumerate())
    {
        view = view.child(
            el().key(format!("{key}-page-{i}"))
                .pixels(&sheet.pixels)
                .w_full()
                .aspect_ratio(sheet.width / sheet.height())
                .fill(rune::Color::WHITE)
                .radius(metrics::RADIUS_CONTROL)
                .border(1.0, color(theme.border))
                .role("img")
                .label(format!("Page {}", i + 1)),
        );
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_edits_only_cancel_previews_of_the_same_typst_document() {
        let typesetter = Typesetter::default();
        let request = |entry: &str, source: &str| {
            typesetter.request(Job::External {
                engine: Engine::Typst,
                source: source.into(),
                snippet: None,
                project: Project {
                    root: None,
                    entry: entry.into(),
                },
                program: "typst".into(),
                revision: 0,
            })
        };
        let first = request("First.typ", "One");
        let second = request("Second.typ", "Two");
        assert!(!first.obsolete());
        let edited = request("First.typ", "New text");
        assert!(first.obsolete());
        assert!(!second.obsolete());
        assert!(!edited.obsolete());
    }
}
