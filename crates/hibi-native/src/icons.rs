//! The Lucide icons Electron uses, drawn at its 1.5 stroke. Lucide is under the ISC License;
//! see <https://lucide.dev/license>. `SMALL_DELTA` is Hibi's own, since Lucide has no δ.

use rune::Icon;
use rune_kit::Glyphs;

macro_rules! lucide {
    ($($name:ident = $id:literal $body:literal)*) => {
        $(pub static $name: Icon = Icon {
            name: concat!("lucide-", $id),
            view: 24.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>",
            ),
        };)*
    };
}

lucide! {
    CHEVRON_RIGHT = "chevron-right" r#"<path d="m9 18 6-6-6-6"/>"#
    CHEVRON_DOWN = "chevron-down" r#"<path d="m6 9 6 6 6-6"/>"#
    CLOUD_BACKUP = "cloud-backup" r#"<path d="M21 15.251A4.5 4.5 0 0 0 17.5 8h-1.79A7 7 0 1 0 3 13.607"/><path d="M7 11v4h4"/><path d="M8 19a5 5 0 0 0 9-3 4.5 4.5 0 0 0-4.5-4.5 4.82 4.82 0 0 0-3.41 1.41L7 15"/>"#
    TAG = "tag" r#"<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5" fill="currentColor"/>"#
    BOLD = "bold" r#"<path d="M6 12h9a4 4 0 0 1 0 8H7a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h7a4 4 0 0 1 0 8"/>"#
    UNDO = "undo" r#"<path d="M3 7v6h6"/><path d="M21 17a9 9 0 0 0-9-9 9 9 0 0 0-6 2.3L3 13"/>"#
    UNDO_2 = "undo-2" r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"/>"#
    REDO = "redo" r#"<path d="M21 7v6h-6"/><path d="M3 17a9 9 0 0 1 9-9 9 9 0 0 1 6 2.3l3 2.7"/>"#
    ITALIC = "italic" r#"<line x1="19" x2="10" y1="4" y2="4"/><line x1="14" x2="5" y1="20" y2="20"/><line x1="15" x2="9" y1="4" y2="20"/>"#
    HEADING_1 = "heading-1" r#"<path d="M4 12h8"/><path d="M4 18V6"/><path d="M12 18V6"/><path d="m17 12 3-2v8"/>"#
    HEADING_2 = "heading-2" r#"<path d="M4 12h8"/><path d="M4 18V6"/><path d="M12 18V6"/><path d="M21 18h-4c0-4 4-3 4-6 0-1.5-2-2.5-4-1"/>"#
    LIST = "list" r#"<path d="M3 5h.01"/><path d="M3 12h.01"/><path d="M3 19h.01"/><path d="M8 5h13"/><path d="M8 12h13"/><path d="M8 19h13"/>"#
    LIST_ORDERED = "list-ordered" r#"<path d="M11 5h10"/><path d="M11 12h10"/><path d="M11 19h10"/><path d="M4 4h1v5"/><path d="M4 9h2"/><path d="M6.5 20H3.4c0-1 2.6-1.925 2.6-3.5a1.5 1.5 0 0 0-2.6-1.02"/>"#
    LIST_CHECKS = "list-checks" r#"<path d="M13 5h8"/><path d="M13 12h8"/><path d="M13 19h8"/><path d="m3 17 2 2 4-4"/><path d="m3 7 2 2 4-4"/>"#
    INFO = "info" r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#
    IMAGE = "image" r#"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#
    STRIKE = "strikethrough" r#"<path d="M16 4H9a3 3 0 0 0-2.83 4"/><path d="M14 12a4 4 0 0 1 0 8H6"/><line x1="4" x2="20" y1="12" y2="12"/>"#
    PILCROW = "pilcrow" r#"<path d="M13 4v16"/><path d="M17 4v16"/><path d="M19 4H9.5a4.5 4.5 0 0 0 0 9H13"/>"#
    QUOTE = "quote" r#"<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/><path d="M5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2 1 1 0 0 1 1 1v1a2 2 0 0 1-2 2 1 1 0 0 0-1 1v2a1 1 0 0 0 1 1 6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/>"#
    MINUS = "minus" r#"<path d="M5 12h14"/>"#
    CORNER_DOWN_LEFT = "corner-down-left" r#"<path d="M20 4v7a4 4 0 0 1-4 4H4"/><path d="m9 10-5 5 5 5"/>"#
    TABLE = "table" r#"<path d="M12 3v18"/><rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 9h18"/><path d="M3 15h18"/>"#
    ELLIPSIS = "ellipsis" r#"<circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/>"#
    GRIP_VERTICAL = "grip-vertical" r#"<circle cx="9" cy="5" r="1"/><circle cx="9" cy="12" r="1"/><circle cx="9" cy="19" r="1"/><circle cx="15" cy="5" r="1"/><circle cx="15" cy="12" r="1"/><circle cx="15" cy="19" r="1"/>"#
    ARROW_LEFT = "arrow-left" r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#
    SMALL_DELTA = "small-delta" r#"<circle cx="12" cy="15" r="6"/><path d="M17 4c-2.5-1.5-8-1.5-8 1.5 0 2 4 3.4 6.5 4.7"/>"#
    TRIANGLE = "triangle" r#"<path d="M13.73 4a2 2 0 0 0-3.46 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/>"#
    CALENDAR = "calendar" r#"<path d="M8 2v4"/><path d="M16 2v4"/><rect width="18" height="18" x="3" y="4" rx="2"/><path d="M3 10h18"/>"#
    CODE = "code-xml" r#"<path d="m18 16 4-4-4-4"/><path d="m6 8-4 4 4 4"/><path d="m14.5 4-5 16"/>"#
    FILE = "file" r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/>"#
    FILE_PLUS = "file-plus-2" r#"<path d="M11.35 22H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.706.706l3.588 3.588A2.4 2.4 0 0 1 20 8v5.35"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="M14 19h6"/><path d="M17 16v6"/>"#
    FILE_SEARCH = "file-search" r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><circle cx="11.5" cy="14.5" r="2.5"/><path d="M13.3 16.3 15 18"/>"#
    FILE_TEXT = "file-text" r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="M10 9H8"/><path d="M16 13H8"/><path d="M16 17H8"/>"#
    FOLDER = "folder" r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#
    FOLDER_OPEN = "folder-open" r#"<path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2"/>"#
    FOLDER_PLUS = "folder-plus" r#"<path d="M12 10v6"/><path d="M9 13h6"/><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#
    FOLDERS = "folders" r#"<path d="M20 5a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h2.5a1.5 1.5 0 0 1 1.2.6l.6.8a1.5 1.5 0 0 0 1.2.6z"/><path d="M3 8.268a2 2 0 0 0-1 1.738V19a2 2 0 0 0 2 2h11a2 2 0 0 0 1.732-1"/>"#
    KEYBOARD = "keyboard" r#"<path d="M10 8h.01"/><path d="M12 12h.01"/><path d="M14 8h.01"/><path d="M16 12h.01"/><path d="M18 8h.01"/><path d="M6 8h.01"/><path d="M7 16h10"/><path d="M8 12h.01"/><rect width="20" height="16" x="2" y="4" rx="2"/>"#
    LAYOUT = "layout-template" r#"<rect width="18" height="7" x="3" y="3" rx="1"/><rect width="9" height="7" x="3" y="14" rx="1"/><rect width="5" height="7" x="16" y="14" rx="1"/>"#
    LINK = "link-2" r#"<path d="M9 17H7A5 5 0 0 1 7 7h2"/><path d="M15 7h2a5 5 0 1 1 0 10h-2"/><line x1="8" x2="16" y1="12" y2="12"/>"#
    LIST_TREE = "list-tree" r#"<path d="M8 5h13"/><path d="M13 12h8"/><path d="M13 19h8"/><path d="M3 10a2 2 0 0 0 2 2h3"/><path d="M3 5v12a2 2 0 0 0 2 2h3"/>"#
    PACKAGE = "package" r#"<path d="M11 21.73a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73z"/><path d="M12 22V12"/><polyline points="3.29 7 12 12 20.71 7"/><path d="m7.5 4.27 9 5.15"/>"#
    COLUMNS = "columns-2" r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M12 3v18"/>"#
    PANEL_LEFT = "panel-left" r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/>"#
    PANEL_RIGHT = "panel-right" r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M15 3v18"/>"#
    PANEL_TOP = "panel-top" r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M3 9h18"/>"#
    RESET = "rotate-ccw" r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#
    SCROLL_TEXT = "scroll-text" r#"<path d="M15 12h-5"/><path d="M15 8h-5"/><path d="M19 17V5a2 2 0 0 0-2-2H4"/><path d="M8 21h12a2 2 0 0 0 2-2v-1a1 1 0 0 0-1-1H11a1 1 0 0 0-1 1v1a2 2 0 1 1-4 0V5a2 2 0 1 0-4 0v2a1 1 0 0 0 1 1h3"/>"#
    SEARCH = "search" r#"<path d="m21 21-4.34-4.34"/><circle cx="11" cy="11" r="8"/>"#
    SETTINGS = "settings" r#"<path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/><circle cx="12" cy="12" r="3"/>"#
    SLIDERS = "settings-2" r#"<path d="M14 17H5"/><path d="M19 7h-9"/><circle cx="17" cy="17" r="3"/><circle cx="7" cy="7" r="3"/>"#
    TERMINAL = "square-terminal" r#"<path d="m7 11 2-2-2-2"/><path d="M11 13h4"/><rect width="18" height="18" x="3" y="3" rx="2" ry="2"/>"#
    SUN = "sun" r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/><path d="m6.34 17.66-1.41 1.41"/><path d="m19.07 4.93-1.41 1.41"/>"#
    CLOSE = "x" r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#
    PLUS = "plus" r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#
    CHECK = "check" r#"<path d="M20 6 9 17l-5-5"/>"#
    CHEVRON_UP = "chevron-up" r#"<path d="m18 15-6-6-6 6"/>"#
    CHEVRONS_RIGHT = "chevrons-right" r#"<path d="m6 17 5-5-5-5"/><path d="m13 17 5-5-5-5"/>"#
    CHEVRONS_UP_DOWN = "chevrons-up-down" r#"<path d="m7 15 5 5 5-5"/><path d="m7 9 5-5 5 5"/>"#
    ARROW_RIGHT = "arrow-right" r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#
    WARNING = "triangle-alert" r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
    COPY = "copy" r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
    LOCK = "lock" r#"<rect width="18" height="11" x="3" y="11" rx="2" ry="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#
    EYE = "eye" r#"<path d="M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0"/><circle cx="12" cy="12" r="3"/>"#
    EYE_OFF = "eye-off" r#"<path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49"/><path d="M14.084 14.158a3 3 0 0 1-4.242-4.242"/><path d="M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143"/><path d="m2 2 20 20"/>"#
    CIRCLE_X = "circle-x" r#"<circle cx="12" cy="12" r="10"/><path d="m15 9-6 6"/><path d="m9 9 6 6"/>"#
    FILE_CODE = "file-code" r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><path d="M10 12.5 8 15l2 2.5"/><path d="m14 12.5 2 2.5-2 2.5"/>"#
    FILE_IMAGE = "file-image" r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5"/><circle cx="10" cy="12" r="2"/><path d="m20 17-1.296-1.296a2.41 2.41 0 0 0-3.408 0L9 22"/>"#
    HISTORY = "history" r#"<path d="M3 3v5h5"/><path d="M3.05 13A9 9 0 1 0 6 5.3L3 8"/><path d="M12 7v5l4 2"/>"#
}

// Typst's own mark, from Simple Icons (CC0 file; the mark stays Typst's), filled in the text color
// and inset further than a stroked icon: a filled letter looks larger than an outline. Typst's
// brand guidelines allow its logo to refer to the compiler: https://typst.app/legal/brand
pub static TYPST: Icon = Icon {
    name: "mark-typst",
    view: 24.0,
    body: concat!(
        r#"<path fill="currentColor" transform="translate(4.8 4.8) scale(0.6)" d=""#,
        "M12.654 17.846c0 1.114.16 1.861.479 2.242.32.381.901.572 1.743.572.872 0 1.99-.44 3.356-1.319l.871 1.45C16.547 22.931 14.44 24 12.785 24c-1.656 0-2.964-.395-3.922-1.187-.959-.82-1.438-2.256-1.438-4.307V6.989H5.246l-.349-1.626 2.528-.791V2.418L12.654 0v4.835l5.142-.395-.48 2.857-4.662-.176v10.725Z",
        r#""/>"#,
    ),
};

// The TeX logo as TeX sets it (`T\kern-.1667em\lower.5ex\hbox{E}\kern-.125emX`), in the
// outlines of New Computer Modern, under the GUST Font License. The thin stroke keeps the
// hairlines from fading at icon size.
pub static LATEX: Icon = Icon {
    name: "tex",
    view: 24.0,
    body: concat!(
        r#"<path fill="currentColor" stroke="currentColor" stroke-width="3.4" transform="translate(0.200 14.965) scale(0.12679 -0.12679)" d="M 68.5 45.2 l -1.9000015 22.500004 h -61.1 l -1.8999999 -22.500004 h 2.4999998 c 1.4000001 16.099998 2.9 19.399998 18 19.399998 c 1.7999992 0 4.3999996 0 5.3999996 -0.19999695 c 2.1000004 -0.40000153 2.1000004 -1.5 2.1000004 -3.7999992 v -52.7 c 0 -3.4 0 -4.8 -10.5 -4.8 h -4 v -3.1000001 c 4.1000004 0.3 14.299999 0.3 18.9 0.3 c 4.6000023 0 14.900002 0 19 -0.3 v 3.1000001 h -4 c -10.5 0 -10.5 1.3999999 -10.5 4.8 v 52.7 c 0 2 0 3.3999977 1.7999992 3.7999992 c 1.1000023 0.19999695 3.800003 0.19999695 5.700001 0.19999695 c 15.100002 0 16.599998 -3.2999992 18 -19.399998 Z"/>"#,
        r#"<path fill="currentColor" stroke="currentColor" stroke-width="3.4" transform="translate(7.241 17.695) scale(0.12679 -0.12679)" d="M 65.200005 25.800001 h -2.5000038 c -2.5 -15.400001 -4.799999 -22.7 -22 -22.7 h -13.300001 c -4.699999 0 -4.8999996 0.6999998 -4.8999996 3.9999998 v 26.699999 h 9 c 9.700001 0 10.799999 -3.1999989 10.799999 -11.699999 h 2.5 v 26.500002 h -2.5 c 0 -8.600002 -1.0999985 -11.700001 -10.799999 -11.700001 h -9 v 24 c 0 3.300003 0.20000076 4 4.8999996 4 h 12.9 c 15.300003 0 18 -5.5 19.600002 -19.400002 h 2.5 l -2.7999992 22.5 h -56.300003 v -3.0999985 h 2.4000003 c 7.7000003 0 7.9 -1.1000023 7.9 -4.700001 v -52.4 c 0 -3.6 -0.19999981 -4.7 -7.9 -4.7 h -2.4000003 v -3.1000001 h 57.7 Z"/>"#,
        r#"<path fill="currentColor" stroke="currentColor" stroke-width="3.4" transform="translate(14.291 14.965) scale(0.12679 -0.12679)" d="M 72.6 0 v 3.1000001 h -1.8999939 c -5.2000046 0 -7.300003 0.5 -9.400005 3.6000001 l -21.099998 31.900002 l 13.700001 20.099998 c 2.2000008 3.2000008 5.5999985 6.3999977 14.5 6.500004 v 3.0999985 l -11.100002 -0.30000305 c -4 0 -8.799999 0 -12.799999 0.30000305 v -3.0999985 c 4 -0.1000061 6.200001 -2.300003 6.200001 -4.6000023 c 0 -1 -0.20000076 -1.2000008 -0.9000015 -2.300003 l -11.399998 -16.899998 l -12.900002 19.3 c -0.19999886 0.29999924 -0.69999886 1.0999985 -0.69999886 1.5 c 0 1.2000008 2.1999989 2.8999977 6.5 3.0000038 v 3.0999985 c -3.5 -0.30000305 -10.800001 -0.30000305 -14.6 -0.30000305 l -13.000001 0.30000305 v -3.0999985 h 1.8999999 c 5.5000005 0 7.4 -0.7000046 9.300001 -3.5000038 l 18.399998 -27.8 l -16.4 -24.2 c -1.3999996 -1.9999995 -4.3999996 -6.5999994 -14.5 -6.5999994 v -3.1000001 l 11.1 0.3 c 3.7000008 0 9.200001 0 12.800001 -0.3 v 3.1000001 c -4.6000004 0.099999905 -6.300001 2.8 -6.300001 4.6000004 c 0 0.9000001 0.30000114 1.2999997 1 2.4 l 14.200001 21 l 15.799999 -23.9 c 0.20000076 -0.4000001 0.5 -0.8000002 0.5 -1.1000004 c 0 -1.1999998 -2.2000008 -2.8999999 -6.5 -2.9999998 v -3.1000001 c 3.5 0.3 10.799999 0.3 14.600002 0.3 Z"/>"#,
    ),
};

/// Rune Kit draws its own geometric glyphs unless every slot is filled, so its close buttons,
/// check marks and chevrons would come from another set. Each slot is named, without a `..`
/// fallback, so one Rune adds later has to be chosen here too.
pub const GLYPHS: Glyphs = Glyphs {
    check: &CHECK,
    check_small: &CHECK,
    chevron_down: &CHEVRON_DOWN,
    chevron_up: &CHEVRON_UP,
    caret_right: &CHEVRON_RIGHT,
    triangle_down: &CHEVRON_DOWN,
    triangle_right: &CHEVRON_RIGHT,
    close: &CLOSE,
    clear: &CLOSE,
    copy: &COPY,
    search: &SEARCH,
    lock: &LOCK,
    eye: &EYE,
    eye_off: &EYE_OFF,
    circle_x: &CIRCLE_X,
    dash: &MINUS,
};

/// The icon of any file in the tree, which holds more than text files.
pub fn of_file(name: &str) -> &'static Icon {
    let text = for_file(name);
    if !std::ptr::eq(text, &FILE_TEXT) {
        return text;
    }
    match rune_kit::file_icon(name).name {
        "kit-file-code" => &FILE_CODE,
        "kit-file-text" => &FILE_TEXT,
        "kit-file-image" => &FILE_IMAGE,
        _ => &FILE,
    }
}

/// The icon a text file has in the file tree, tabs and lists.
pub fn for_file(name: &str) -> &'static Icon {
    let ext = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    if ext.eq_ignore_ascii_case("typ") {
        &TYPST
    } else if ["tex", "sty", "cls"]
        .iter()
        .any(|e| ext.eq_ignore_ascii_case(e))
    {
        &LATEX
    } else {
        &FILE_TEXT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typst_and_latex_files_have_their_own_icons() {
        for (name, icon) in [
            ("a.typ", &TYPST),
            ("a/B.TYP", &TYPST),
            ("a.tex", &LATEX),
            ("a.sty", &LATEX),
            ("a.cls", &LATEX),
            ("a.md", &FILE_TEXT),
            ("typ", &FILE_TEXT),
        ] {
            assert!(std::ptr::eq(for_file(name), icon), "{name}");
        }
    }
}
