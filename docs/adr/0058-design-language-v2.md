# ADR-0058: Design language v2: chrome that follows the theme, colour for state only, shared tokens everywhere

- **Status:** Accepted
- **Date:** 2026-12-22
- **Revises:** [ADR-0018](0018-enterprise-design-system.md) (dark chrome in both themes)

## Context

The owner asked for an enterprise-grade redesign with three explicit rules: no generic "AI dashboard" look, no random colourful icons, and no wasted space. Their screenshot of 0.2.0-alpha.1 on KDE Plasma, together with the golden images and a read of the code, showed these problems:

- In light theme, the title bar and sidebar stayed dark navy (ADR-0018). Next to a light desktop and a light window frame this reads as two products glued together. With the desktop's own title bar on Linux (ADR-0057), the dark strip under a light title bar made it worse.
- The Home page's quick actions and summary tiles each had their own colour: orange, green, blue and purple. The colours meant nothing, and they competed with the colours that do mean something (errors, warnings, health).
- Settings was one long column of cards with a 900 px cap, leaving the right half of a wide window empty, and no way to jump to a section.
- The wordmark's "FORGE" and the splash used gold. The owner's new logo is silver and blue.
- About 90 font sizes, 20 Material colours and a dozen colour literals were written directly in workspace code instead of coming from the tokens, so sizes and colours drifted between workspaces.
- In dark theme, the notification's info icon was white on the light notification background, and so invisible.

No frontend-design skill was available in this environment. The rules below follow established desktop IDE practice (JetBrains, VS Code, Visual Studio): neutral chrome, one accent colour, colour reserved for state, dense but legible type.

## Decision

1. **The chrome follows the theme.** In light theme the title bar, sidebar and status bar are light neutral greys (`chrome #EDEFF2`, border `#D9DDE3`, text `#1B2230`, muted `#566173`, selection `#D6E2F8`). In dark theme they stay as they were. The window frame and the app's chrome now match the desktop in both themes.
2. **One accent colour for decoration; colour carries state.** Icon tiles and summary tiles use the accent tone. Success, warning, danger and info appear only where something is in that state: run status, health, validation, network mode, errors.
3. **Brand blue from the logo.** `brandBlue #5AA7F0` on dark surfaces and `brandBlueDeep #0F5A9E` on light surfaces (about 6.5:1 on white) replace gold in the wordmark, splash halo and splash spinner.
4. **Settings has a section index.** It sits at the left, as in desktop IDEs, highlights the section in view and jumps to a section on click. Below 880 px the column is shown alone.
5. **Workspaces use the tokens.** Font sizes come from `HdsType`, meaningful colours from `context.hds` or the `ColorScheme`, and spacing from `HdsSpace`. The exceptions are deliberate and listed in the change: diagram labels that scale with zoom, data colours in charts and diagrams, and code cells.
6. **Contrast is tested.** A unit test checks the WCAG ratio of every text and background token pair, in both themes: 4.5:1 for body text and 3:1 for large text and for icons. The existing workspace accessibility test (Flutter's text-contrast and tap-target guidelines) keeps running in both themes.

Unchanged: the bundled Inter and JetBrains Mono fonts, the dark palette, density, the shared components, keys and tooltips (tests depend on them), and the Windows and macOS app-drawn frame.

## Consequences

- Golden images for Home, SQL Studio and the splash were regenerated. A visual diff against the old ones is expected.
- Light-theme users see a light workbench throughout. Anyone who preferred the dark chrome with light content can use the dark theme.
- New workspace code is expected to use tokens. A reviewer can find stray literals with `rg "fontSize: [0-9]|Colors\.(?!transparent)" apps/desktop/lib packages`.
- No feature was added or removed. Disabled "planned" items stay disabled.
