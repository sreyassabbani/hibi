"""The README's clips. Each function is one take, in the order things happen."""

# Backdrops: colour, centre (0 to 1 across and down) and spread. From the icon's wings and paper.
WING = [(0x5F82D6, 0.1, 0.1, 0.4), (0xA79FE0, 0.85, 0.05, 0.4), (0xF3DFC1, 0.95, 0.95, 0.38), (0x86A8EA, 0.2, 0.95, 0.4)]
DUSK = [(0x3F4E94, 0.05, 0.15, 0.4), (0x8E7CC9, 0.8, 0.1, 0.4), (0xE7A98B, 1.0, 0.95, 0.36), (0x5A6CC0, 0.25, 1.0, 0.4)]
PAPER = [(0xF6E9D3, 0.1, 0.1, 0.42), (0xC9D3F3, 0.9, 0.05, 0.4), (0xB4AEE4, 0.95, 0.95, 0.38), (0xF2D9B8, 0.1, 0.95, 0.4)]


def also(name):
    """Setup: open another note in a second tab."""

    def step(c):
        c.press("cmd", "p")
        c.wait(0.2)
        c.event(type="type", text=name, every=0.01)
        c.wait(0.4)
        c.press("Enter")
        c.wait(0.1)

    return step


def story(c):
    """The top of the README: one note, from an empty page to a finished one."""
    c.wait(0.7)
    c.zoom(1.36, (650, 300), lead=0.2)
    c.type("Sun by ten. Counted **31 common blues** before lunch.\n\n", pace=0.043)
    c.type("/math", pace=0.08)
    c.wait(0.45)
    c.press("Enter")
    c.wait(0.2)
    c.type("N(t) = \\frac{K}{1 + Ae^{-rt}}", pace=0.055)
    c.wait(0.4)
    c.press("Down")
    c.type("\n\nLabel the photos", pace=0.05)
    c.wait(0.25)
    c.press("cmd", "l")
    c.wait(0.45)
    c.type("\nCheck the count", pace=0.05)
    c.wait(0.4)
    c.click((313, 307))
    c.wait(0.5)
    c.move((269.5, 306))
    c.wait(0.2)
    c.drag((300, 354), seconds=0.7)
    c.wait(0.5)
    c.move((560, 470))
    c.wide()
    c.wait(3.8)


def math_still(c):
    c.press("cmd", "shift", "\\")
    c.wait(1.0)


def writing(c):
    c.wait(0.7)
    c.zoom(1.36, (650, 440))
    c.click((312, 549))
    c.wait(0.5)
    c.click((600, 390))
    c.wait(0.3)
    c.type("\nPainted lady, *just one*, by the **old willow**")
    c.wait(0.7)
    c.press("Down")
    c.wait(1.0)
    c.wide()
    c.wait(1.0)
    c.press("cmd", "p")
    c.wait(0.6)
    c.type("common", pace=0.09)
    c.wait(0.5)
    c.press("Enter")
    c.wait(2.4)


def math(c):
    c.wait(0.6)
    c.press("cmd", "shift", "\\")
    c.wait(1.1)
    c.zoom(1.36, (650, 330))
    c.click((400, 422))
    c.wait(0.3)
    c.type("\nIts solution is $N(t) = \\frac{K}{1 + Ae^{-rt}}$.", pace=0.07)
    c.wait(1.4)
    c.wide()
    c.wait(2.0)


def blocks(c):
    c.wait(0.6)
    c.zoom(1.36, (650, 330))
    c.click((640, 199))
    c.wait(0.2)
    c.type("\n\n/")
    c.wait(0.6)
    c.type("quo", pace=0.14)
    c.wait(0.4)
    c.press("Enter")
    c.wait(0.2)
    c.type("Bring the good binoculars.")
    c.wait(0.5)
    c.move((420, 262))
    c.move((269.5, 255))
    c.wait(0.25)
    c.drag((300, 474), seconds=1.0)
    c.wait(1.0)
    c.wide()
    c.wait(1.9)


def split(c):
    c.wait(0.6)
    c.move("t-note-1")
    c.wait(0.15)
    c.drag((880, 330), seconds=1.2)
    c.wait(0.8)
    c.move("split-resizer")
    c.wait(0.2)
    c.drag((548, 365), seconds=0.85)
    c.wait(0.35)
    c.click((711.5, 203))
    c.wait(1.5)


def as_it_is(c):
    c.wait(0.2)


CLIPS = {
    "story": (story, WING, {"open_note": "North bank.md", "blank": True, "theme": "catppuccin-frappe"}),
    "math-still": (math_still, DUSK, {"open_note": "Population model.md", "theme": "hibi-dark"}),
    "themes-still": (as_it_is, PAPER, *({"open_note": "Common blue.md", "theme": theme} for theme in
                     ("catppuccin-latte", "nord", "catppuccin-frappe", "hibi-dark"))),
    "writing": (writing, WING, {"theme": "catppuccin-frappe"}),
    "math": (math, DUSK, {"open_note": "Population model.md", "theme": "hibi-dark"}),
    "blocks": (blocks, PAPER, {"theme": "hibi-light"}),
    "split": (split, WING, {"open_note": "Population model.md", "theme": "catppuccin-mocha",
                            "setup": [also("reading"), also("population")]}),
}
