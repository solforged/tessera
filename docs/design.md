# Design

How the browser client looks and behaves. Tokens live in `web/src/tokens.css`;
components use tokens, never raw values. Orrery gives the workshop a midnight
desk, an ink-blue canvas and gilt focus. Reference slips, registers and
perspective sheets carry the same type hierarchy into floating and comparative
surfaces.

Status: applied to the shell, the outline and the table. The permanent global
rail and inset workspace are being evaluated in the running app. Later stages
add their sections here before they are built.

## Principles

1. **The text is the interface.** Controls stay quiet until hover, focus or
   selection, and every action is also reachable from a visible control.
2. **Act where you are looking.** Controls attach to the block they affect.
   Popups open at the caret or at their trigger, never at a pane edge.
3. **Give each meaning a distinct form.** Structure is a neutral bullet. A tag
   is a tinted pill with its name; a built-in tag that has a glyph (`#task`,
   `#question`, `#project`, `#source`) is its glyph at the bullet, never a pill.
   Task state is a glyph. Color never carries meaning alone, and tag hues never
   reuse status hues.
4. **Work happens in panes.** Tables, views, fields, settings, search results
   and references open in a pane. Dialogs are for short controls and
   confirmations only.
5. **Summaries in the row, details on selection.** A block shows its state as
   compact trailing metadata; field rows appear as children under it.
6. **Calm by night and day.** A midnight shell frames the ink-blue canvas, or a
   vellum one by day. Gilt marks focus and primary actions. Surfaces are made of
   something: sheets, leaves laid on them, wells pressed into them. Only
   floating layers cast deep shadows.
7. **Built for long sessions.** 28 px rows, 15 px writing, a 760 px measure.
   Apparatus labels are 12 px and its figures 11.5 px; no two levels sit a pixel
   apart.
8. **Keyboard and pointer parity.** Menus show shortcuts beside actions. Vim is
   optional. Unavailable menu items remain in the arrow-key order. Focus or
   hover shows their reason, also exposed as an accessible description;
   activation leaves the menu open without running the action.
9. **Three words.** The interface says atom, tag and field. Block, page, type,
   kind and capability stay in the schema, the API and the code; "supertag" is
   never used.

## Tokens

### Type

Three voices separate writing from publication and apparatus. IBM Plex Sans
Variable is bundled for your writing, inputs and ordinary controls. Piazzolla
Variable is bundled in normal and italic for the names of things and for what
someone else wrote: page titles, heading rows, library and work titles,
displayed highlights, quotes and the reader. A quotation, highlight or passage
from a book or article stays in Piazzolla wherever it is shown, including inside
an outline row.

The workshop's own sentences stay in Plex wherever they appear, including an
outline row that cites a source: glosses and standfirsts, positions and
questions, and their previews in Find and on hover. Read projection prose,
including its in-place editor, stays in Piazzolla. The font belongs to the
projection, never to focus. A work is named in Piazzolla italic, as a
bibliography sets it: a source page's title, library and shelf titles, Reading
titles and Inbox links. Berkeley Mono sets figures only, used when installed
with system monospace fallbacks; its commercial font files are not bundled.

Inline code shares the figures' mono stack. Monaco follows Menlo in it, so a
glyph that Berkeley Mono and Menlo lack, such as `‖` in `KL(p ‖ q)`, stays in a
mono face instead of falling back to the system serif.

Piazzolla takes its optical size from the font size
(`font-optical-sizing: auto`), so a title is drawn from the display cut and a
quote from the text cut; nothing sets the axis by hand, and titles carry no
negative tracking. Page titles use weight 430, heading rows 460 and work titles
530, in both themes.

The apparatus is the survey's lettering: labels in small Plex, figures in mono.
`--apparatus` sets labels, Plex 400 at 12 / 16: breadcrumbs, save state,
eyebrows, sidebar section names, picker metadata, field names and resurfaced
source lines. `--figures` sets what the machine knows, Berkeley Mono 400 at 11.5
/ 16 with tabular numerals: counts, dates, clock times, progress, sigla, ids and
paths. A line that holds both sets each part in its own voice. UI labels stay in
sentence case; a label set in capitals, such as a rubric, an eyebrow or a
chapter, uses `--caps`, Plex 500 at 11 px tracked `--tracking-caps` (.09em). Key
hints (`⌃⇧F`, `⇧↵`, `Space`) keep the figure size in the sans voice.

Plex has no modifier glyphs, so `web/src/ui/keys.css` adds a face to the Plex
family with ⌃ ⇧ ⌘ ⌥ ↵ and the four arrows, drawn by `mise run fonts:keys` at
Plex's cap height and stem. Without it each system's fallback drew them, at
mismatched sizes on Android.

| Token              | Size / line | Use                                                                                      |
| ------------------ | ----------- | ---------------------------------------------------------------------------------------- |
| `--text-apparatus` | 11.5 / 16   | Figures in Berkeley Mono                                                                 |
| `--text-caps`      | 11 / 16     | Capital labels in Plex, tracked                                                          |
| `--text-meta`      | 12 / 16     | Pills, labels and the apparatus                                                          |
| `--text-control`   | 13 / 18     | Buttons, menus, sidebar, table cells                                                     |
| `--text-body`      | 15 / 24     | Writing and inputs in Plex                                                               |
| `--text-quote`     | 17 / 26     | Quotes and displayed highlights in Piazzolla                                             |
| `--text-h3`        | 17 / 24     | Heading 3                                                                                |
| `--text-h2`        | 20 / 28     | Pane and section titles, and heading 2 in the outline                                    |
| `--text-h1`        | 26 / 32     | Heading 1, view and dialog headings                                                      |
| `--text-title`     | 36 / 42     | Page titles in Piazzolla                                                                 |
| `--text-figure`    | 64 / 64     | A count set as a title figure, as Review's due count and Today's tiles at their own size |

The steps are 11.5, 12, 13, 15, 17, 20, 26 and 36 px. A count that heads a tile
or a review queue is a Piazzolla lining figure, never mono.

### Space and size

Steps 2, 4, 8, 12, 16, 24, 32, 48 px.

| Element                    | Size                |
| -------------------------- | ------------------- |
| Row height                 | 28 px               |
| Indent                     | 24 px               |
| Measure                    | 760 px              |
| Gutter left of the measure | 48 px               |
| Sidebar                    | 208 px              |
| Global rail                | 48 px               |
| Pane header                | 36 px               |
| Pointer targets            | 24 px               |
| Icons                      | 16 px, 14 px inline |

On a coarse pointer (a touch screen), targets grow to 32 px and rows to 36 px.
Row menus that wait for hover elsewhere stay visible.

Every screen composes its page spacing from shared tokens, so moving between
screens never shifts the title or the text column.

| Spacing                        | Distance                                                 |
| ------------------------------ | -------------------------------------------------------- |
| Pane inset                     | 24 px; 16 px below 600 px                                |
| Pane header to first line      | 24 px; 16 px below 600 px                                |
| Eyebrow line to title          | 4 px                                                     |
| Title to metadata or mode tabs | 8 px                                                     |
| Whole heading block to body    | 16 px                                                    |
| Between sections               | 24 px                                                    |
| Section head to first item     | 8 px                                                     |
| Inside and between boxed cards | 16 px                                                    |
| After the last item            | 48 px, plus the height of any bar fixed over the content |

Page titles are Piazzolla at 36/42 px, 26/32 px below 600 px. A title written
with tags shows the text without its tag tokens: built-in behavior tags lead it
as their glyph, as on an index heading, and other tags follow it as pills at
meta size; renaming edits the authored text. The [reader](surfaces/reader.md), a
[live review session](surfaces/cards-review.md) and Find keep their own spacing.

### Color

Orrery uses midnight `--shell` (#0a0d13), ink-blue `--canvas` (#0e121a),
parchment `--text` (#e6e1d6) and gilt `--accent` (#d8aa55). Muted text is cool
gray. Rubric red `--danger` (#d97a6b) marks danger and short insertion rules.
The `--warning` color is warm orange. Doing and scheduled work are blue, and
done is sage. Type and highlight hues stay separate from these roles.

Orrery by day is the light theme: the same roles on vellum, a `--canvas` of
#f8f5ee inside a #ebe5d8 shell, ink `--text` (#1f1b15), antique gold `--accent`
(#80560a), oxblood `--danger` (#ad3a2b) and a deeper steel blue. It overrides
color tokens only, under `:root[data-theme="light"]`; type, space and shape
never change, and reader figures are not dimmed. Every text role (`--muted`,
`--faint`, `--accent`, `--danger`, `--warning`) holds 4.5:1 on each surface it
is drawn on, including the selected row and the tan hover and selection washes,
in both themes.

[Settings › Appearance](surfaces/settings.md) chooses System (the default,
following the operating system), Light or Dark per device, stored in local
storage rather than the workshop. The entry imports `shell/theme.ts` first so
the page paints in the right theme. `index.html` paints the system theme before
any stylesheet loads, and `theme-boot.js`, a blocking script every entry page
loads first, reads a stored Light or Dark choice onto the root so that choice
paints from the first frame; the CSP allows no inline script.

| Role                                                                                     | Token                                                  |
| ---------------------------------------------------------------------------------------- | ------------------------------------------------------ |
| Shell: global rail and sidebar                                                           | `--shell`                                              |
| Table headers and banners                                                                | `--surface`                                            |
| Canvas: panes                                                                            | `--canvas`                                             |
| Raised: popups, pills, chips                                                             | `--raised`                                             |
| Hover, selection, divider, control border                                                | `--hover` `--selection` `--line` `--control-border`    |
| Selected text, in the editor, static rows and the reader                                 | `--text-selection`                                     |
| Text primary, secondary, tertiary                                                        | `--text` `--muted` `--faint`                           |
| Gilt accent and focus ring                                                               | `--accent`                                             |
| Warning, danger                                                                          | `--warning` `--danger`                                 |
| Type hues, pills only                                                                    | `--type-1` to `--type-6`                               |
| Task states, stage 3                                                                     | `--status-*`                                           |
| Highlight colors: reader ink under the line, nameable on midnight, dots at full strength | `--highlight-yellow` `-green` `-blue` `-red` `-purple` |

Pills take a 12% tint of their hue with a 30% border. A selected row adds a 2 px
gilt bar at its left edge; keyboard focus inside a menu looks the same, never a
ring.

Controls share six shapes:

- **Modes and tabs:**
  [Library states and Highlights processing](surfaces/library.md),
  [Agenda, Week and Tasks](surfaces/tasks-agenda.md),
  [Review's Due, New and All](surfaces/cards-review.md),
  [reader settings](surfaces/reader.md), and a creator's role. They are Plex
  labels with faint mono counts. The current one is gilt with a 2 px gilt rule
  beneath the whole tab, label and count alike, never a box or fill. Strips that
  switch views (Library states, Review queues, Agenda modes) stand on a hairline
  baseline, and every tab's rule lands on it. Forms use these tabs instead of
  native selects.
- **Menu triggers and date ranges:** bordered buttons, blind stamps: a `--leaf`
  face with a `--line` hairline that brightens to `--control-border` on hover.
- **Primary actions:** a page's one main action (Read, Start review, Pair,
  Apply) is a gilt stamp, the `stamp` class: a gilt hairline over a faint gilt
  wash, lit along its top. A press drives it 1 px into the sheet.
- **Text fields:** wells in `--well`, shaded at their upper lip by
  `--well-shade`, with no border. Focus draws a 2 px gilt baseline.
- **Capture slips:** Agenda's Add a task and Today's Inbox capture are index
  slips at 52 px: a `--leaf` with a 2 px gilt spine at its left, registration
  ticks at its right corners, a gilt plus and a ruled line to write on. The
  shortcut or plan sits at the end as a blind-stamped key in mono. Focus gilds
  the ticks and draws the rule in gilt from the left over `--motion-ink`.
- **Section heads:** [Today's sections](surfaces/journal.md#section-heads),
  [Agenda's groups](surfaces/tasks-agenda.md#groups) and a type page's Template
  section share one head, an `h2`: the name in Piazzolla at `--text-h2` in
  `--text`, a hairline rule, a mono count or state in `--faint`, then at most
  one action as a bordered button or menu trigger. A collapsible head puts its
  chevron before the name. A danger group tints only its name, in `--danger`; a
  folded head dims its name to `--muted`. Groups inside a section, such as
  Upcoming's days, use a sans subhead at 13 px and weight 500 in `--muted` with
  a `--faint` qualifier and no rule.
- **Apparatus heads:** sidebar, [Settings](surfaces/settings.md), backlinks and
  picker groups use the apparatus: an optional rubric numeral in mono, the name,
  a hairline rule, then state or count at the right in `--faint`, with the
  chevron last on collapsible ones. A rule appears only when it ends in a count,
  a state, or a chevron.

Clock times, counts and result lines (`07:00`, `1 of 1 task`, `15 of 15 rows`,
`1 card · 1 due`) are mono; sentences never are. Planning facts (`since Fri 23`,
`due Tuesday`), priority words, repeats and actions are sentences in Plex. Civil
dates in the apparatus read as ISO, `2026-10-03`.

Focus has one frame per control:

| Focused control  | Appearance                                                                  |
| ---------------- | --------------------------------------------------------------------------- |
| Text field       | A 2 px gilt baseline inside the well, with no outer ring                    |
| Capture slip     | Its ticks turn gilt and its ruled line is drawn in gilt                     |
| Mode tab         | Faint rule beneath its label                                                |
| Current mode tab | Keeps its gilt rule; its label brightens and an inset gilt ring shows focus |
| Other controls   | Gilt ring                                                                   |

### Shape and elevation

Radius 2 px for controls, 3 px for popups, zero for the workspace and resurfaced
slips, full for pills. Popups have a 1 px `--line` border and `--popup-shadow`;
dialogs `--dialog-shadow`. The workspace frame has a 1 px `--line` border and no
shadow. Rows and tables cast none.

Each pane has 9 px registration corners 4 px inside its content, clear of
toolbars, gilt when active and `--line` otherwise. A reader whose controls have
faded takes its corners with them. Popups carry a 24 × 2 px rubric mark at the
top. The rail workshop name has an oculus mark in gilt.

A [resurfaced slip](surfaces/journal.md) sits on `--raised`, marked by its
highlight color as a 2 px bar at the left. The apparatus source line carries the
short source title, chapter or passage and date, with Open, Keep and Mute beside
it.

### Material

Surfaces are cut from one material, a survey sheet: the
[shape](#shape-and-elevation) says where a thing sits, the material says what it
is made of. Elevation is told by tone and edge, never by a deep shadow on the
page.

| Layer | What it is                                               | Drawn with                                                                                                                                             |
| ----- | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Sheet | A pane or popup                                          | `--paper-grain` laid over its contents, so rows that paint the canvas share the fiber; the workspace is lit along its top by `--lit-edge`              |
| Leaf  | A tile, slip, or blind-stamped control laid on the sheet | `--leaf`, a 1 px `--lit-edge` along the top and a `--contact-shadow` where it touches; tiles carry 8 px registration ticks (`--tick`) at their corners |
| Well  | A text field pressed into the sheet                      | `--well` and `--well-shade`, lit along its lower lip                                                                                                   |
| Ink   | Hover and press                                          | Hover is a wash of `--hover`; a press darkens the control and sinks it with an inset shade                                                             |
| Stamp | A primary action                                         | Gilt hairline over a faint gilt wash; it sinks 1 px when pressed                                                                                       |

A journal tile lifts 1 px when hovered, its shadow deepens and its ticks turn
gilt.

Orrery by night is cyanotype, not parchment: every layer stays cool (a
blue-white lit edge, a blue-tinted leaf, black contact and well shade, a fine
sparse blue-white grain), so nothing warm floats over the ink-blue and grays it.
Orrery by day is vellum: warm contact shade, `--raised` leaves, a fine fiber
with a slow mottle, and an ink-wash hover rather than an ocher one.

### Motion

Motion acknowledges an action without delaying it: 140 ms for popup entry and
sidebar movement, 90 ms for popup exit and hover feedback, with a short ease-out
and no bounce. Popups travel 4 px; toasts and the reader's selection toolbar
rise the same distance.

Its vocabulary comes from the desk: ink is drawn, leaves are laid down, marks
are stamped. Rules and bars draw from an edge, a page settles from the side it
lies on, a new mark arrives in gilt that fades to its resting color. Nothing
springs, bounces or overshoots. Old content stays until its replacement is
ready, so a change happens once, at the moment of replacement, never on stale or
empty content.

- Clickable button icons scale subtly on hover, focus and press. Rows, pills and
  list items fade their hover fill.
- Fold and disclosure chevrons turn rather than swap. A menu trigger's trailing
  chevron turns while its menu is open. Recent, related sections, review history
  and every other disclosure glide open and closed in place, in WebKit and
  Firefox as in Chrome; a closing one turns its chevron at once.
- A revealed answer fades in. The save state icon turns while saving.
- The agent dock slides in from its edge while the workspace glides to make
  room, and fades out on close. A toast rises out as it rose in. A drill-in menu
  glides its box between page sizes. A scrim fades with its sheet or with the
  narrow sidebar.
- A theme switch changes every color in one frame; no control eases from the old
  theme while the surfaces already show the new one. Crossing a breakpoint
  switches the layout at once.
- In the [reader](surfaces/reader.md), a page slides to the next in 220 ms
  (`--motion-page`), following a finger that drags it and finishing from where
  the finger let go. Past a chapter's edge the page fades a step aside and the
  next fades in from the side it lies on.
- A new highlight draws its band under the words left to right in 420 ms
  (`--motion-ink`). The reader's toolbar and book map drift 4 px toward their
  edges as they fade.
- The reader's text and a [source page](surfaces/library.md) fade in once they
  are ready rather than arriving in pieces. The note sheet's writing area rises
  from the bottom edge, and the sheet fades away once the note is kept.
- A mode strip's gilt rule glides from the old tab to the new one over 220 ms,
  like a ruling pen along the baseline. It appears in place when a strip first
  shows, follows count and width changes without gliding, and only glides for a
  tab the reader chose.
- A selected row's accent bar and the Library's opened-source marker draw down
  from the top over `--motion-ui`.
- A cover image fades in over `--motion-ui` the first time it loads; one already
  loaded shows at once.
- Reduced motion sets durations and travel to zero and disables icon scaling.

Pane destinations enter on target identity, not on document updates: a reader
learning its snapshot, or a review changing deck inside its pane, is not a new
arrival and replays nothing. A navigation turns one leaf with a view transition,
whichever pane it happens in. The outgoing content stays on screen until the
incoming surface has something to show (up to 100 ms, so a slow surface never
freezes the window for long). It then lifts away over `--motion-fast` while the
new content settles from 12 px (`--motion-leaf`) over `--motion-page`, from the
right going forward and from the left going back. An earlier journal day turns
back.

Only the pane's content is part of the transition, so the sidebar keeps its
hover and answers clicks throughout. Pane chrome changes at once without moving,
the other pane does not move, and pointer input passes through to the new page
during the motion. A source cover visible on both sides, on the shelf or a
Reading now card and on the source page, travels between them.

Only one transition runs at a time. A navigation that arrives in the same pane
before the previous one has shown its new view folds into it. One that arrives
once it is on screen ends it and turns again, with the old leaf lifting away
from the opacity and offset it had reached rather than snapping to full first,
so no bare frame or pop lies between turns. A surface still loading after the
hold keeps its own entry fade for when it lands, and a surface that landed
inside the turn adds none. The first pane of a launch has no outgoing content
and enters with one fade. Without view transitions the content fades and rises
by `--motion-distance` over `--motion-ui`.

The row of panes moves as one transition too. Opening a pane beside, closing
one, folding a pane into its spine and revealing it from there glide the panes
that stay to their new place and width over `--motion-page`; a pane that arrives
settles like a leaf, one that leaves fades out, and a pane and its spine give
way to one another. Switching between panes at tab width, and the Read, Outline
and Compare tabs of an atom, fade the new panel in over `--motion-ui`.

An explicit editing destination skips the pane-turn snapshot and activates its
live caret immediately. A zoomed editor with local text does not wait for
catalog metadata before accepting input. The source header and field apparatus
keep their space hidden until their metadata is ready.

During a caret handoff, the requested editor's readiness controls delivery of
typed text and Backspace corrections. Delivery is not controlled by a timeout.
Pointer actions, navigation, Escape or focus moving to another editable cancel
the handoff. Other editing keys and shortcuts end collection and retain native
handling; the captured prefix still reaches the requested caret once.
Composition and shortcuts are never replayed.

Surfaces mark what the motion waits for. A lazily loaded surface counts as
pending until it renders, and a surface root carries `data-pane-pending` while
it has nothing of its target to show. The reader instead carries
`data-pane-loading`: restoring its position needs animation frames, which a held
transition never gives, so the leaf turns at once and its text fades in where it
lands. Agenda, Compare, filing queue and atom projection (Read, Outline) panels
fade in over `--motion-ui` when their tab is chosen, judged in the frame after
the click so the tab's own handler has run; the outgoing panel is not copied, so
a long list costs nothing to leave and input belongs to the new panel
immediately. A panel that holds its own tab strip does not fade, since the tab
just pressed would dim with it, and a tab that navigates or cross-fades has its
own motion.

In the [Library](surfaces/library.md) a change happens once. A control answers
the click at once (a tab's rule, a pressed filter, the search text), while the
content it governs keeps showing the previous result until the new one is ready,
then changes in a single step: the panel cross-fades from the old content to the
new over `--motion-ui` with a view transition, with no blank or half-faded
frame, and a toolbar row appearing above it carries it down in the same motion.
A refresh that changes nothing visible does not fade. Changing Library tabs is
not a navigation and never replays the pane's entry.

A Library refresh keeps each unchanged row as the same object, so cards, shelf
covers and a cover traveling back from a source page stay mounted. Reading now
cards keep the last source they read and take the article or book format from
the row, so a card returns with its cover or spine and chapter line as it left
them.

A side column, such as the catalog card, opens only once it has something to
show. In that frame the page beside it moves over to make room, gliding from its
old place over `--motion-page` rather than jumping, while the column settles in
from 12 px and fades in; closing glides the page back. Showing another item in
an open column swaps its content in place without moving or fading the column.

No animation runs while typing or restoring scroll. Reduced motion prevents
content animations and view transitions, and removes tab-rule and sidebar-bar
transitions entirely.

Outline folds animate the visible descendant group and following rows over
`--motion-ui`, rather than running one animation per descendant. Outgoing
children remain until collapse finishes; virtualization stays bounded and the
active editor stays mounted. Reversing a fold settles the previous transition
first. Reduced motion changes the tree immediately.

## Shell

![Desktop shell layout](images/shell-layout.svg)

Desktop pointer dimensions, not to scale. The pane detail shows the measure and
row controls, and the apparatus margin that eligible wide concept pages gain;
split panes do not.

### Voices by job

Mono is for what the machine knows: ids, dates, counts, paths and sigla, never a
word that names something. Labels around those figures are small Plex, the
lettering on a survey sheet. Key hints are the exception, in sans at figure
size. Sans is for what you write and for places and actions. The serif is for
what was written to be read.

Glyphs mark places (Today, Agenda, Revisits, Review, Library) and kinds of page;
one glyph stands for one place everywhere it appears, and actions that read well
as a word keep the word. Place glyphs are drawn from circles and rules like the
oculus, with an optional filled hub.

### Global rail

Permanent across every pane. A three-column grid:

| Position             | Controls                                                                                                                              |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| Left                 | Sidebar toggle, the Tessera wordmark in tracked Piazzolla capitals with its oculus and workshop-path tooltip, then the bare sync mark |
| Center of the window | Find or create with the Commands icon in one 400 px search-shaped control                                                             |
| Right                | Icon-only Layout button                                                                                                               |

Find or create shows the eye glyph and opens its picker beneath the search
trigger; Commands opens the command palette. Find's creation rows open a page
directly or pass the query to the shared creation slip. Layout opens the active
view beside, moves to the next pane, evens pane widths, closes the active pane
or toggles the sidebar. Global controls are never duplicated inside pane
headers.

In the macOS app the rail is the window's title bar. The window buttons sit
centered in its height over its left end, so its start moves in by
`--window-controls-width` (84 px) except in full screen. Dragging any part of it
that is not a control moves the window, and double-clicking zooms it.

### Sidebar

Width 208 px. The desk has no heading: Today, Agenda, Revisits, Review and
Library, in `--text` with their glyphs, each with live state at the right in
mono.

| Destination | Live state                                                 |
| ----------- | ---------------------------------------------------------- |
| Today       | Weekday and day                                            |
| Agenda      | Tasks planned for today, in `--danger` when any is overdue |
| Revisits    | Questions and notes due for a revisit                      |
| Review      | Cards due                                                  |
| Library     | Unprocessed highlights                                     |

Zero counts are left out. Counts refresh after each committed change, canceling
a refresh still in flight, and disappear rather than go stale when a request
fails.

After the desk, sections appear in this order:

1. Pinned, shown only when a page or saved table view is pinned.
2. The [Index](surfaces/notes.md).
3. Unpinned saved Views whose type is not a kind in the Index.
4. Collapsible Recent.

Section headings are apparatus: a mono rubric numeral counted over the sections
shown, the name, a hairline rule and a mono count. Saved table views have a pin
control on hover or keyboard focus, always shown on a screen without hover.
Pinning is stored per workshop alongside page pins. Task views and decks are
selected in their own destinations.

Fields closes the Index's Notes shelf with its field glyph and live definition
count, including zero. It opens the global Fields register and reads selected
there. This fixed register row is excluded from tag and kind pickers. The Index
directory offers the same row.

The workshop switcher sits at the foot above a hairline, with an icon-only
Settings button beside it. It is one line: the folder name with its first letter
capitalized. The default is `Main`. A non-default workshop uses `--warning`. How
the workshop syncs belongs to the rail's sync mark, which on the Mac counts the
paired devices (`1 device synced`) and appears only once a device is paired. The
menu lists available workshops and checks the open one. A place line appears
only for a workshop outside the workshops folder or one that shares its name
with another. Shared names show the full path. `Open or create…` opens Settings
› Workshops. A Sync group offers `Pair a phone…` or `Devices` on the Mac,
`Sync now` and `Devices` on a copy, or `Use my Mac's workshop…` on an unpaired
phone. The path remains in the trigger's tooltip.

Settings › Workshops lists registered workshops and workshop folders found in
the workshops folder. Open or create accepts a name or a full path. Settings ›
Backups starts with one sentence on automatic backups and retention, then a
Database and files row with Back up now. Earlier backups and Other workshops
fold into disclosures; both offer confirmed deletion. The
[settings surface](surfaces/settings.md) defines the rows and states.

### Workspace frame

The panes share one square inset canvas, with a 12 px outside gutter at the
right and bottom. Collapsing the sidebar adds the same gutter on the left. The
rail and sidebar use the same shell surface.

### Panes

The workspace is a row of up to four panes. Each has a header, in this order:

1. Back and forward. Each pane keeps its own history, and a reload restores up
   to ten steps either side of the current one, so a split comes back with every
   Back and Forward as it was left. Browser Back and Forward do not step through
   panes.
2. The glyph of the place or page kind, gilt in the active pane. Typed pages
   reuse the outline's loaded kinds, falling back to explicit page types and the
   loaded index; questions and projects use their capability glyphs.
3. The pane's number while split, in faint mono.
4. Breadcrumbs or the pane title in the apparatus.
5. Save state.
6. The Vim mode when on.
7. The page menu.
8. Close while split.

Opening beside lands in the pane right of the one it came from, replacing what
is there or adding a pane at that position, so the pane you started from never
changes. A fifth pane closes the pane farthest from it. A list (Library, an
index, a table or the research desk) with a pane to its right opens its rows
there on a plain click and keeps focus, so it stays the list; its divider
carries a small arrow toward that pane.

Panes share the width equally until a divider is dragged. Dragging snaps at a
third, a half and two thirds of the pair and shows the snap in a mono slip;
arrow keys move a focused divider by 5%, a double click evens the row, and
widths persist with the row. No pane is narrower than 420 px: panes the window
cannot fit fold into 32 px spines at the row's ends, showing the pane's number
in rubric red over its title set vertically. Clicking a spine shows that pane,
and the row slides to keep the active pane in view.

While split, the active pane's header carries a 2 px gilt rule along its top.
Inactive panes mute their title and hand their tab rules the control border.
Gilt is reserved for the active pane.

Holding ⌘ (Ctrl elsewhere) over anything that opens shows where a click will
land before it happens: a gilt frame over the pane it would replace, or a
hatched ghost of the new pane labeled `New pane N`, adding when a pane will
close. Dragging a page link, a sidebar page, a backlink, a related block, an
index entry or a Library row onto a pane shows the same guide: dropping on the
pane replaces it, and dropping on its left or right edge inserts a new pane
there. Escape cancels a drag.

Below 840 px of window width the row becomes pane tabs, numbered, over the
active pane; spines, dividers and header numbers step aside.

A table pane is titled with its saved view's name, else its type's, and an index
pane with its kind's plural. Breadcrumbs reserve at least twelve characters for
the current title and ellipsize its ending; ancestors may shrink. Below 840 px
of pane width, the depth dial collapses to its current iris in `--muted`,
without the gilt well, and unavailable projection tabs, Read's reason and the
Vim tag step aside. Below 600 px of pane width, ancestors, the kind glyph and
unavailable history buttons step aside too. If the remaining controls cannot
share a line with the title's minimum, they wrap instead of erasing the title.

On journal days the page menu leaves out what only titled pages can do (Rename,
Merge into…, Description, Stream and Question) rather than listing it disabled.
Saved shows as a 4 px dot with a hidden label only after the service
acknowledges the text. Queued and fast saves keep the quiet dot but its hidden
label says Saving…; slow saves, offline and errors speak in sans, errors in
`--danger`.

The Vim mode shows only in the active pane, as a hairline-boxed apparatus tag of
fixed width:

| Mode                              | Appearance    |
| --------------------------------- | ------------- |
| Normal                            | `--text`      |
| Insert                            | Gilt          |
| Visual                            | `--selection` |
| Atoms, while moving between atoms | `--muted`     |

The mode labels share a fixed width, so a mode change never shifts the header.

[Journal headers](surfaces/journal.md) also hold their own previous-day,
calendar and next-day controls; these always target the owning pane. Page errors
stay under their owning header. Workshop recovery feedback appears once above
every pane, so activating a pane cannot move a control between pointer-down and
click.

Non-page panes (table, fields, settings, agenda, review, library, reader, index)
share the workspace frame.

### Agent dock

The agent dock is a 360 px column right of the workspace, framed like it, so
opening beside never pushes it away. The rail's agent glyph, a four-point star
in `--agent` (inquiry's steel, never the gilt), or ⌃⇧A shows and hides it; the
choice is kept per device. Below 1048 px it lies over the panes as the sidebar
does, and below 600 px it takes the screen. It hides in reader full screen and
does not exist in the browser demo.

From the top:

1. A header: the glyph, `Agent`, the model in use as an apparatus menu of the
   connected models with Models…, and Hide.
2. Context: an apparatus line, `Reads N pages · drag links here to add`, over
   one chip per page in a shown pane (a zoomed pane sends its block). × leaves a
   pane's page out and strikes its chip through; + takes it back. Links, rows
   and references dragged onto the dock add chips of their own, whose × removes
   them.
3. The thread: `You` and `Agent` in the apparatus over each turn. Your words sit
   on `--raised`. The agent's text renders references as links. Reading and
   searching show as faint apparatus lines (`Read Asabiyya`). Each change it
   makes is a card with a 2 px `--agent` bar: its page in tracked capitals, what
   it did, then Show, which brings the row into view in its pane or opens the
   page beside and lights the row once, and Undo. An undone change reads Undone;
   a refused undo says why under the card.
4. The composer: three lines, Enter sends and Shift-Enter starts a line; Send
   turns into Stop while the agent works, and Clear empties the thread when it
   rests.

With no model connected the thread says `Connect a model` and offers Models.
Rows the agent changed carry a 2 px `--agent` bar at the left and the agent
glyph in the outside rail, above any backlink count; the glyph opens the change
with Undo. Marks last as long as the thread.

Settings › Models lists the models the agent dock can use: name, then mono kind,
model and whether a key is saved, and the address. Each has Test, Edit, Remove
and Make default. Remove asks `Remove?` (or `Remove it and its key?`) inline
with Cancel and Confirm, and Test waits for its answer.

Adding or editing opens a form in place. Presets (Anthropic, OpenAI, OpenRouter,
Ollama, llama-server) fill the name and address. API chooses Anthropic or
OpenAI-compatible. Model is typed as the provider names it. Key is write-only,
with Forget the saved key. Models and keys stay on the machine, outside the
workshop, its backups and sync.

### Narrow layouts

| Width         | Behavior                                                                                                                                                                                   |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Below 1048 px | Sidebar becomes a toggleable modal overlay: opening it moves focus in, a scrim fades in over the panes, Escape or a click on the scrim closes it, and focus returns to its toggle          |
| Below 840 px  | Working-pane tabs show one pane at a time, in the mode-tab style: rubric pane number, apparatus title, gilt rule under the current pane, and a close beside each tab that closes that pane |
| Below 600 px  | Find or create, Commands and Layout retain accessible labels on icon controls; workspace gutter shrinks to 4 px                                                                            |

While the sidebar is open, a shade in the shell color dims the workspace beside
it. Tapping or clicking the shade closes the sidebar. Hidden navigation is inert
immediately, including during its exit.

Below 600 px:

- Outlines take the 16 px pane inset like every page. Titles and headings start
  at that edge, only the bullet stays left of the text, and the fold and block
  menu move to the end of the row being edited or selected.
- Field labels stack above values, so long values keep the measure.
- The [library search](surfaces/library.md) takes its own line above sort,
  export and add.

The global rail stays visible in every layout except the cover screen (a touch
screen under 600 px: phones and the Fold's cover), whose shell follows the
phone's own conventions:

- **Edge to edge.** The page reaches the screen edges on `--canvas`, under the
  status bar and above the home indicator; the workspace frame, gutter and
  registration corners step aside.
- **Navigation bar.** The pane header becomes a 52 px bar of 44 px glass
  controls floating over the page, clear of the status bar. Its leading control
  is the Index capsule on a tab's landing (today's journal, Agenda, Review,
  Library) and a Back circle everywhere else. At the right the pane's own
  controls share one glass group (New, Settings, the atom's ···), and a surface
  adds its own through `NavEnd` before them.

  The inline title is prose, never ISO (`Thursday` over `October 29`), centered
  in the room between the controls. It arrives once the page's large title, its
  first `h1` or the element marked `data-large-title`, has scrolled under the
  bar, and it fades out again as the title returns. A surface sets a different
  title with `NavTitle`, and `glass` puts it in its own capsule where text runs
  under the bar. Nothing is drawn under the bar: no hairline, no fill. Journal
  days keep the calendar in a glass circle and drop previous and next day. The
  quiet Saved dot is hidden; saving, offline and errors still speak, in the
  title's place.
- **Creation.** New (`+`) appears on today's journal and Agenda landings, where
  it starts a note or a task scheduled for the shown day, and on kind pages,
  where it starts that kind. The Index page has a Settings gear instead. Other
  pushed pages, Settings, Revisits, Review, Library and the reader have no New.
- **Atom actions.** Atom projection and outline depth move into checked groups
  under View in the atom menu. The bar holds navigation and the scrolled title.
- **Bottom bar.** A floating glass capsule 62 px tall holds Today, Agenda,
  Review and Library, with a magnifier for Find in a separate 62 px glass circle
  at its right; the bar sits 12 px above the screen's foot, or 13 px less than
  the home indicator's inset when that is larger, and pages reserve
  `--page-bottom-space` for it. Each tab keeps its own Back stack, including its
  Index and pushed pages, and stays gilt on an ink wash throughout that stack.
  Switching tabs restores the last page and reading position. Opening the
  current place again adds no Back step. Tapping the current tab pops to its
  landing; tapping again scrolls that page to the top. Agenda carries a
  `--danger` badge with the overdue count. Library's long press lists the note
  types in use.
- **Index page.** Index opens a pushed page with its title and a quiet atom
  count, then plain Atoms, Sources, Work, Tags and Loose groups. Revisits is the
  first Atoms row. Empty kinds fold into one counted disclosure so their
  destinations stay discoverable without filling the list. Saved views appear
  once in Views, with New view last and pinning in each view's actions menu;
  they do not repeat under kinds or Pinned. Recent follows, then the workshop
  switcher, Settings and Fields as full rows at the foot. Pinned pages keep
  their own section when present. Today, Agenda, Review and Library stay in the
  tab bar. Back returns through the tab's history; the drawer never opens on the
  cover screen, and the sidebar command opens this page instead.
- **Glass and scroll edge.** Glass controls use `--glass-fill` with a
  `--glass-blur` backdrop blur and `--glass-ring`: `--glass-shadow`, a
  `--glass-edge` hairline and a `--lit-edge` along the top. The page runs under
  both bars; behind each, a blurred fade of `--canvas` (the scroll edge) keeps
  what scrolls under them from reading between the controls. Surfaces space
  their content from `--page-top-space` and `--page-bottom-space`, and a
  scroller's `scroll-padding` keeps a caret or anchor clear of the bars. With
  reduced transparency glass is solid `--raised`. Web code asks `isPhone()` from
  `ui/phone.ts` rather than repeating the media query.
- **Buttons.** Three kinds, all capsules and 44 px: `stamp` (the screen's one
  gilt primary), `tint` (an ink-wash secondary; the desktop's bordered button is
  one) and `plain` (text in ink). `size="sm"` is the inline 34 px size and
  `size="lg"` the 52 px full-width one at a screen's foot. An icon-only button
  is a circle. There is no 1 px square box and no boxed stepper. Desktop keeps
  the hairline leaf and the gilt stamp it has.
- **Leaf, list, `seg` and search.** A `leaf` is a 14 px-radius tile or group,
  lit along its top. `ListGroup` sets a Plex label above a leaf of 48 px
  `ListRow`s, with hairlines starting at the text and a chevron on rows that
  push; `PropertyRow` puts a field's label at the left and its value at the
  right. `Seg` chooses among two to four settings in a 44 px well whose chosen
  segment is a leaf; `.mode-tabs` strips only switch a screen's views.
  `SearchWell` is the one search and filter field: a capsule well with the glyph
  inside and a gilt baseline on focus. Sheets are 34 px radius.
- **Touch input.** Key hints are hidden, the caret and selection are gilt, no
  band paints on a row at rest or being edited (the editing row's bullet turns
  gilt), the hover ··· on outline rows is gone and a 450 ms press on a row opens
  its context menu, and no focus ring draws until a hardware keyboard's Tab.
  While a row is edited with the keyboard up, a floating accessory sits on the
  keyboard's top edge: a glass capsule of Outdent and Indent, Make task, Link
  and Tag, and Undo, with a gilt Done circle at the right. Link writes `[[]]`
  (or wraps the selection) and Tag writes `#` at the caret, so the completions
  take over; Make task is off on a row that is already a task.
- **Back and top.** A rightward swipe from the first 20 px at the left edge
  follows the finger on pushed pages, returning past one third of the width or a
  fast fling, otherwise settling back. Tab landings, readers, text selections
  and horizontally scrolling controls keep their own gestures. With reduced
  motion, Back happens only on release without a following animation. An iOS
  status-bar tap scrolls the active pane to the top; ordinary top scrolling is
  smooth unless reduced motion is enabled.
- **Phone sheets.** Sheets omit the desktop popover's red rubric tick, and a
  touch that opens one lights none of its rows. A sheet is modal and dims the
  page behind it with a scrim; see [Popups and feedback](#popups-and-feedback).
  Atom and row action menus leave out Open beside; the atom menu puts the ID,
  Copy ID and creation date behind a quiet Info row at its foot. Desktop menus
  keep their existing layout.
- **Immersive surfaces.** The reader and an active review session hide the
  shell's bar and draw their own glass one. The reader has Back, the book title,
  Aa and ⋯ at the top and a bottom capsule for contents, highlights and search.
  Its folio lifts above the capsule without reflowing the text. Review lands on
  the deck overview with Start. A session shows Close, the deck title, its
  progress and session actions, and Close keeps every grade given.
- **Kind pages.** Their tabs read List, Table, Fields and Cards. List and Table
  share one search row under the tabs. The List options sheet contains grouping
  and filters, the controls to save a view, and Select. Its Group, Filters and
  Save as view editors open inside it rather than as sheets on a sheet, so
  Escape backs out to the options list first. Letters jump from a rail at the
  right edge, and checkboxes appear only in Select mode.

The rail's sync status moves to a row above the bottom bar, shown only while
sync is not Synced. A book's breadcrumb is its title alone, and the bottom bar
steps aside while the keyboard is up, in a review session and while reading.
Unfolding brings the usual shell back around the same page.

### Mac menus

Settings opens from the Tessera menu. File › New offers Atom (⌘N), Question
(⌥⌘N), Task, Card, Project and Source…. File also offers Open Today (⌘T), Import
Book… and Add to Today (⌘E), using the same commands as the web shell and
bringing the main window forward. The Dock menu offers Add to Today, New Atom
and New Question through those same commands. About shows the release version
with the build hash in parentheses when available.

### Measure

Outline content is at most 760 px, centered, so a note's title sits where every
other screen's title does. A gutter of two pointer targets (48 px, 64 px on
touch) hangs left of it for row controls. Panes share the width; text never
shrinks to fit.

The first four visual depths have equal indentation steps; subsequent steps get
progressively smaller, approaching but never reaching eight normal steps or one
quarter of the pane's content width, whichever is smaller. A bare mono
nesting-depth number in the left gutter identifies each compressed row. Ancestor
threads retain the first four levels, and field slots use the same compressed
positions. Stored depth, row accessibility levels, folding and zoom keep the
full hierarchy.

### Find or create

One picker searches pages, blocks, highlight quotations and authored text or
tags, and the passages inside books; a leading `>` switches to commands.
Everything, Highlights, Books and Pages chips filter grouped results under
apparatus headings and mono live counts, in this order:

1. Highlights.
2. Atoms, or Books when every result is a book page.
3. Creation rows, when a non-empty Everything or Atoms query has no exact title
   match.
4. In your books.

A block already shown as a highlight is not repeated among the note results.
Other note matches occupy one column, with their text clamped to two lines and
the containing page title as apparatus beneath. Queries with no full-text word
tokens, including emoji and punctuation, match authored display text literally
and never turn empty name folding into a wildcard.

Creation rows offer Add “{q}” to library for a whole source identifier, or
Create question “{q}” for an inferred question, then Create atom “{q}” and
Create “{q}” as…. A question or page creates directly and opens its Outline body
caret; both show ⇧↵ beside. Add opens the Source slip with the query. Create as
opens the inferred kind (otherwise Atom) into New atom, anchored to the search
field with the Kind row focused. The preview names the selected action, using
Choose a tag for “{q}” for Create as.

| Result     | Search and metadata                                                                                                                                                                           |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Highlights | Case-insensitive quotation, authored text and tag matching against up to 500 highlights loaded once per opening                                                                               |
| Passages   | Search starts after three characters, debounces by 100 ms and cancels superseded requests; up to 40 matches. Source siglum, chapter when available and paragraph number                       |
| Books      | What the source is (its Form, such as Paper, else EPUB, Article or Record), then its reading percentage and highlight count once each is above zero                                           |
| Pages      | The exact identity name (title tags removed, then NFC-normalized and Unicode-casefolded) comes first, including a locally created page not yet in server search, and suppresses creation rows |

At wide widths the finder has equal index and preview halves. It shows page
titles with their first lines, block matches with nearby rows, or a passage
between its neighbors. A block preview dims the nearest ancestors and marks
gaps in the outline. It highlights the match and scrolls it into view. Passage
previews mark highlight ranges and every search term. Block previews scroll
their outline independently of the page title and opening keys.

On the touch cover Find and Commands fill the keyboard-resized visual viewport
on an opaque canvas backdrop, so the page's glass controls cannot show through.
A capsule well at the top holds the glyph and query (with a clear control once
there is text) and a gilt baseline on focus, with a glass × Cancel circle at its
right. Under it a four-segment control chooses the scope (Everything,
Highlights, Books, Atoms).

Results run top-down from the field: once words are typed the first atom is
labeled Best match and the other atoms follow it unlabeled, then highlights,
then creation rows, then book passages; with no query the atoms are unlabeled. A
phone's matched word is a gilt wash, a page hit's meta line names its kind (a
source names what it is, then any percentage and highlight count, the figures in
mono), and extra hits on one page fold into `N more in {page}`.

The creation row reads Create “{q}” in a heavier weight. There is no Choose a
type… row (a link or question is still inferred). Nothing is highlighted at
rest: the keyboard cursor row shows only after an arrow key from a hardware
keyboard, and Return opens the best match. The writing pane also fits this
viewport and reveals the active caret. Agenda capture stays above the keyboard,
and date pickers keep their actions visible while their body scrolls.

- Enter opens or creates in the invoking pane; passages and highlights open at
  their place in the [reader](surfaces/reader.md), and ⌘Enter opens beside.
  If the window is too narrow for another pane, Find explains why and keeps
  the query open without opening or creating a note. Enter during a pending
  search waits for that query's results. Editing the query, changing scope
  or closing cancels that intent.
- Arrows select and Escape closes. Only plain Home and End select the first and
  last result; modified chords retain native query editing. Scope chips return
  focus to the query. Creation errors keep the entered title intact.
- Tab drills into page-result children and Shift-Tab returns; a drilled search
  never offers root-page creation.
- New atom opens the shared creation slip with Atom and New atom selected,
  top-centered without a trigger and anchored when invoked from a button. Its ⌘N
  hint appears only in the desktop app. The cover uses a floating sheet titled
  New, with a Close circle at the left and Add as the gilt stamp at the right of
  its head, no second Cancel, no breadcrumb rubric and no keyboard hints.

  Under the line a four-segment Kind control (Note, Task, Question, Card) and a
  labeled Into segment (the Today sections, then An atom, which opens the atom
  picker and then shows the chosen atom) replace the kind chip and the Into
  chips. A pasted web address still infers Link and leaves Note lit. A question
  defaults to Today as a note does. Projects, tags and sources keep the chip,
  and Source is chosen from Library's Add or from Find’s explicit request.
  Existing titles offer Open atom. Typed drafts offer File as their kind when
  needed.
- Creating from Find or the slip commits a first block with the page and opens
  its unzoomed Outline with the body caret live. A gist becomes that block's
  text, except for projects, where it sets the outcome shown in the header and
  leaves the body empty.

  Kind-specific field rows sit between gist and Similar atoms, with apparatus
  labels, value columns and hairlines. Question metadata, the first perspective,
  project deadlines and up to four template fields save with creation. Longer
  templates show More fields after creating.

  Filled fields on existing pages are read-only. Tab moves through title, gist
  and rows to Create. Typing immediately after submit continues into the body,
  including while the page loads. Shift+Enter in the slip opens beside.
  Shift+⌘Enter creates another without navigating. Opening an existing page does
  not force an editing caret.

Command mode starts with Go to:
[Highlights, Unfiled, Sources](surfaces/library.md),
[Agenda week, Agenda tasks](surfaces/tasks-agenda.md),
[This week, This month, This quarter and This year](surfaces/journal.md),
followed by each workshop type's index and table. The period commands open
today's journal with its corresponding inline ledger, not an agenda period. ⌘
opens these destinations beside. The query stays visible while the longer
command list scrolls. Page Up and Page Down move by a screen of commands.
Home and End select the first and last command without leaving command mode.
Navigation, This atom, View and Editing follow with their shortcut hints.

Create groups New atom, New question (⌥⌘N), New project, New task, New card, Add
source and Add to today (⌘E), plus New {kind} for every page kind in the slip's
More menu. Typed commands lock their kind. Tasks and cards start in Today.
Command queries match titles, sections and keywords: `>capture` finds Add to
today, `>todo` finds New task, and source keywords include book, article, paper,
library, import and ISBN. ⌥⌘N also works in the browser. The macOS app lets its
menu dispatch the shortcut once.

With no command query, This atom lists only applicable actions; searching
retains the full catalog, including unavailable actions with their reasons. Copy
atom reference copies the active page's workshop link. Undo and Redo remain in
Commands with ⌘Z and ⌘⇧Z, and Compare perspectives remains searchable alongside
the visible Compare projection tab.

Renaming a titled atom to an existing title offers **Merge into “Title”**. The
atom menu's **Merge into…** uses the picker. A confirmation explains that the
merge is permanent. Built-in tag pages allow case-only renames. The engine
refuses a different name. Their Delete and Merge actions stay disabled with the
engine's refusal, such as `Task is a built-in tag and cannot be merged.`

The surviving page keeps its title and receives the duplicate's blocks, with
matching field entries appending their values. References, aliased references,
tags and memberships redirect to the survivor, so its backlinks include both
pages' former incoming links. Journal days, the Fields page and library sources
cannot be merged; source-details title collisions remain errors.

The permanent merge confirmation stays a bounded short-control popup, with the
shared popup heading and control-sized explanation rather than expanding to the
titles' intrinsic width.

## Surfaces

- [Library](surfaces/library.md): Library pane, adding sources, the inspector,
  the Highlights desk, source pages, sigla, collections and citation chips.
- [Reader](surfaces/reader.md): reading books and articles, navigation,
  selection, highlights, notes and reader settings.
- [Tasks and agenda](surfaces/tasks-agenda.md): tasks, planning, work sessions,
  projects, Agenda, Week and Tasks.
- [Journal](surfaces/journal.md): journal days, the period trail, Today's tiles
  and template sections, and Add to today.
- [Cards and review](surfaces/cards-review.md): card authoring, card state,
  review queues and review sessions.
- [Perspectives](surfaces/perspectives.md): perspectives, Compare, questions and
  answers.
- [Notes](surfaces/notes.md): Index, finding aids, note header, aliases, type
  icons and names.
- [Fields and tables](surfaces/fields-tables.md): Fields register, field and
  type pages, tables and views.
- [Research desk](surfaces/desk.md): linked question, perspective and
  cited-source queries.
- [Settings](surfaces/settings.md): workshop and device settings, Appearance,
  time zone and sync controls.

## Block row

```text
gutter            measure
[⋮] [›]   (•)  Text of the block  #book  #source      ◷ Oct 4  3
handle fold  bullet text         type pills              trailing
```

### Handle, fold and block menu

Handle and fold live in the gutter and show on hover, focus and selection. The
handle opens the block menu and drags. The fold is hidden on leaf rows, and a
collapsed block shows a ringed bullet. Below 600 px both sit at the end of the
row being edited or selected instead. Prose outlines whose content column is at
most 856 px wide keep their text and standfirst on the title edge. Their block
controls follow the text when selected or focused, and collapsed or card markers
remain available at rest.

Dragging starts after a small movement and shows an indented horizontal drop
line: the upper or lower half of a row chooses before or after its subtree,
moving right of its text edge makes it the first child, and moving left chooses
an ancestor depth. A selected row moves the whole selection with its subtrees in
one undo step; the pane scrolls at its edges, Escape cancels, and drops cannot
cross the zoom boundary or enter a moved subtree.

The titled Atom actions menu names its block in at most two apparatus lines.
Edit, Insert below, Move…, Copy reference and Open beside come first. Move
contains Indent, Outdent, Move up, Move down, Move to atom… and, on journal
days, Integrate. Move to atom opens the shared page picker and places the
selected roots with their subtrees at the end of the chosen page, preserving
identities and capabilities in one undo step. The source page stays open and
offers Undo.

Choosing a Move to atom destination reserves its undo step before saving. Undo
requested while the move is pending waits for its acknowledgment, then reverses
the move without undoing earlier text.

Named Image, Field, Task, Project, Perspective, Question, Assessment, Relation,
Cards and Citation managers appear only when present, retaining each when
features coexist. Add field… and Make… follow; Make adds only absent features
and keeps the note's text. Archive or Unarchive and Delete… remain last and
preserve selection and subtree scope. Zoom and Select stay in Commands, with
their bullet, gestures and keys intact. Drill-ins replace the rows in place
under a title and Back control. Closing or completing an action returns keyboard
ownership to the editor or outline.

Clicking the edited row's fold chevron or task checkbox keeps the editor owning
the keyboard. Saving or canceling a page title returns ownership to the outline.
Structural edits finish any pending fold animation before unfolding and editing
their caret target.

### Bullets and prose

The bullet is a filled dot in `--faint`, 24 px target, gilt on hover and
selection. Click or ⌘. to zoom (⌘⇧. zooms out), drag to move. The page title
aligns with the bullet column; below 600 px the bullet is the first thing in the
row, just inside the title's edge.

[Journal days](surfaces/journal.md) show bullets.
[Titled pages](surfaces/notes.md) read as prose. On a prose page the bullet
rests hidden and returns on hover or selection, where it still zooms and drags,
and a collapsed block keeps its ringed bullet. Depth starts as 1 px `--line`
threads under the first four ancestors' bullet columns. Deeper rows retain their
compressed indentation and mono depth cue.

Show bullets and Hide bullets under Appearance… in the page menu override a
page's default; overrides are stored per workshop with the pins. Appearance also
holds Show archived or Hide archived. Editing, keys and export are the same in
both.

### Gloss and depth

A titled page's gloss is an entry for the built-in Gloss field among its
top-level blocks, added or edited from Description… → Gloss in the page menu or
the palette, which create the field and put the entry first. Adding the entry
and its empty value is one undo step.

The definition's standfirst role sets it at `--text-gloss` in Plex, muted, on
the text edge, with no field label. The same role works on any definition,
including one named Summary. Clicking edits its sentence, and an empty gloss
says what to write. Reference preview cards show the page's first standfirst
under the title and leave it out of their rows.

Titled pages have four depths:

| Depth        | Visible content                                                                                                            |
| ------------ | -------------------------------------------------------------------------------------------------------------------------- |
| Gloss        | The gloss alone                                                                                                            |
| Opening      | The gloss and the top-level text before the first top-level heading                                                        |
| Perspectives | The opening, every heading whose parent shows, and perspectives directly under a shown heading, each closed to its own row |
| Full         | Full                                                                                                                       |

The dial sits in the pane header as four irises whose pupils widen with depth,
the current one gilt in a `--surface` well, followed by its name in sans. Below
840 px of pane width only the current iris shows, opening a Depth menu of all
four; neither a desktop split nor a phone sacrifices its title to the other
stops.

`[` and `]` step it when no block is being edited, and the palette has a command
per stop. Depth belongs to the pane's history entry, so back, forward and reload
restore it. A zoomed page always shows in full, and the dial hides there and on
journal days. Read and Compare keep its place empty, so the projection tabs
never move under the pointer. Rows that leave the list stop being edited or
selected.

Structural edits reveal their caret target. If the current depth hides an
inserted or moved block, the pane switches to Full before editing it.

A zoom's trail is the pane header's breadcrumbs. Each crumb reads its row as a
reader sees it, card operators as arrows and inline code without backticks,
after the page's tagless title. The page repeats it above the title only below
600 px of pane width, where the header keeps just the current crumb. A journal
zoom is titled with its spoken date (Tuesday, October 13), as the day itself is.

If another pane deletes the zoom target, the pane resolves to its nearest
surviving ancestor or the page root. Breadcrumbs and the depth dial follow that
resolved target.

### Text and type pills

Text is the block body. References render inline in the accent without an
underline, which appears in the accent on hover. Wrapped references align left.
A click opens the reference in its pane. A ⌘-click opens it beside (Ctrl-click
off Mac). A page named by a perspective's holder or an attribute value is a name
rather than a prose link: it keeps the text's color with a `--line` hairline
underline and turns gilt on hover or focus. While a block is edited a reference
stays one label: clicking or tapping it puts the caret at its nearer end, so the
row keeps its shape and the ID never shows.

References to blocks that contain references use the same live display pipeline:
the outer label reads the inner labels, not stored IDs. Quote summaries,
breadcrumbs and field-kind previews use that pipeline too.

At rest, `**bold**`, `*italic*` and inline backticks render as bold, italic and
code. `[label](https://example.org)` and `[[https://example.org|label]]` show
the authored label as an external link. Editing shows their unchanged source;
clicking formatted prose places the caret at its source position.

Tag pills follow the text at meta size, with their glyph from the registry.
Clicking a pill opens a menu: open the table, open the tag, remove a manual
membership. A text membership says so instead of offering removal. The checkbox,
question mark, project flag and source glyph are the pills for `#task`,
`#question`, `#project` and `#source`; their text tokens stay hidden at rest.
Editing shows those tokens as glyph-and-name widgets, with their authored source
exposed when the caret enters. Other built-in tags, such as `#Person`, keep
their glyph-and-name pills.

### Field entries

[Field entries](surfaces/fields-tables.md) are children rendered with a field
icon and muted name; editing one shows the name as an atomic widget, never the
reference ID. Values are ordinary child blocks.

A field whose values are all leaves reads through its definition's role.
Standfirst values sit as sentences under their owner, without labels. Attributes
and citations form one aligned bed: the field icon takes the bullet slot, the
name sits in a 168 px muted column beside the first value, and later values
follow with the name left blank. Citation references read as siglum · locator.
Prose fields follow the bed at full measure, with their label above. A name that
does not fit wraps. Fields whose values have children, and an entry being
edited, retain two levels. Phone labels stack above values.

A page's own fields read as a specimen block under the imprint, as the site sets
title, standfirst, imprint, then text. Names are apparatus in `--faint` without
the field icon, starting on the title edge. Attribute values are
`--text-control` in `--muted`, and a dotted hairline separates rows. On phones
each name sits over its value, both on the title edge. Nested fields sit inside
prose and keep the bed above; journal days and the reading register set fields
their own way.

- Clicking a name opens a menu titled with the field name and its owning note as
  context: Open field definition, Definition…, Templates… and Remove from this
  atom last. Definition groups Format…, Options… or Links to…, Hide…, Role… and
  Counts as…; Format opens the change preview on the field page. Templates holds
  Add to or Remove from each owning type's template and is omitted without an
  owning type. Nested choices replace the rows in place with a header Back. The
  block menu's Field manager and the leader key `f` open the same menu.
- An entry with no value shows its name and a blank value; clicking the blank
  adds a value and edits it. Blank values show no text.
- Backspace at the start of the first inline value does nothing; at the start of
  a later one it joins the value above.
- A page that opens on a field selects its value row instead of editing.
- Enter on a selected field begins filling its first value.

Each kind has its own value editor, the same in outlines and tables:

| Kind                          | Click                                                                                                                                 | ⌘-click                 |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- | ----------------------- |
| Choice                        | The pill opens its options: type to filter, Create option for a new name, Clear                                                       | Opens the option beside |
| Relation                      | The pill opens its target; the blank space after it, or Enter on the selected value, opens a picker of the target types               | Opens the target beside |
| Date                          | Opens a plain calendar without task dots or a planning legend, with Today as its only preset; a year or year-month can still be typed |                         |
| Checkbox                      | A control that writes `yes` or `no`; other spellings stay text                                                                        |                         |
| Text, number, URL, identifier | Edits the text                                                                                                                        |                         |

Choice and relation values never show their reference text. Their pills sit
centered on the label's line. Insert below (`o`, or the block menu) on a choice
or relation value adds a blank value and opens its picker. Leaving a blank value
that is not the entry's first removes it. A value its kind cannot read keeps its
text with the tables' dotted `--warning` underline and the problem in its
tooltip; identifiers and target constraints are checked only in tables and on
field pages.

### Field area

Every block or page with field entries or template fields has a field bed at
rest. Populated fields stay visible. A page's missing template slots stay
visible under its heading, since the page itself is never selected or edited; a
nested owner's missing template and recipe slots appear only while it or one of
its fields is focused. Slots never add content until used.

Tasks keep only their checkbox and compact planning facts at rest. Focus opens
one bed for task-backed and user fields, in template order, with muted labels,
dotted row rules and a thin left rule. Built-in marks belong only to template
editing, not this bed. Tab moves among its controls and Escape closes it. On
narrow touch screens the bed is one bottom sheet: title, stacked labels and
values, 44 px targets, inline dates, Add field, and Each change saves to this
atom. Richer pickers replace its contents rather than stack. An appointment
starts with Scheduled and any added user fields; Make task retains the atom and
date.

- On a page, an Add field line in the apparatus closes the area, followed by a
  small gap before the notes.
- On a nested block, `+ Field` appears at the end of its last field row while
  the block or one of its fields is hovered, selected or edited, without
  changing any row's height.
- A page or block without fields adds one from Add field… in its page or block
  menu, or with `name::`.

Slots read as suggestions: the name in `--faint` and no value text. On a page,
slot names take the specimen block's apparatus without the icon, the value reads
`Add…` in `--faint`, and a dotted hairline follows each slot. Slots share the
field labels' edge and sit on the canvas outside the row's hover and selection.
A slot adds the entry with a blank value and opens its kind's editor; a checkbox
slot adds a ticked value.

Add field opens a picker with missing template fields under the template's name,
then Other fields, and Create field for a new name. Task built-ins appear only
for task atoms. Its list shows about eight rows before scrolling and opens below
its trigger, flipping only when below does not fit. A perspective instead begins
with From this recipe: Gist, Work, then its subject's explicit or derived
criteria. A suggested field takes its recipe or template place among the
entries; another follows the last entry. Each addition is one undo step.

A definition's Hide setting (Never, When empty, Always; see the
[domain model](domain-model.md#types-and-fields)) leaves its entries and slots
out of outlines. A field the owner's type requires is the exception while it has
no value: its slot shows even at rest, outside the focused owner. An entry stays
while it or one of its values is edited or selected. The area then counts
`N hidden`, which reveals that owner's hidden fields in this pane.

Hide and template changes from the field menu belong to the field and the type
rather than the note, so they offer the Undo toast instead of joining the page's
undo history.

Inserting or removing a value transfers its area and measured height in one
layout update, without briefly shrinking or growing the scrollable page.

Clicking a value or pressing Enter on a selected field enters filling mode for
that owner. Tab and Shift-Tab move through its fields and missing slots in
recipe or template order, creating an entry only when reached. Shift-Enter adds
a newline. Enter on an empty value leaves for the next ordinary row under the
owner. While its value picker has a query or an arrow-key highlight, Enter picks
instead. Escape leaves without moving. Each value keeps its normal undo
grouping. Outside filling mode, Tab and Shift-Tab still indent and outdent
ordinary outline rows.

### Capability metadata

Capability metadata follows the source text without replacing it. Clicking a
task glyph completes the task, or reopens a done or canceled one. Right-click or
⌘⇧Enter opens the status menu, which marks the current status. Open hover
previews the done color.

[Planning facts](surfaces/tasks-agenda.md) read in mono relative to today
(`today`, `tomorrow`, `Fri 16`, `17 Oct`, `due Fri 16`, `every week`). A missed
date reads `since Tue 6` or `was due Thu 8` in `--danger`. Priority is three
rising bars filled to its level: high in `--danger`, medium in `--warning`, low
in `--muted`, unlit bars in `--line`; its name is the tooltip and accessible
label.

| Task state           | Appearance and controls                                                                                                                                                  |
| -------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Open without facts   | Plan, a hairline chip with the calendar glyph in `--muted`, only under hover, focus or selection; a page's own task always shows it. Hover brightens its border and text |
| Done                 | `done today` and muted text; no Plan                                                                                                                                     |
| Canceled             | Only muted, struck-through text; no Plan                                                                                                                                 |
| Parent               | `1/2` for its done subtasks, canceled ones left out                                                                                                                      |
| Running work session | A pulsing dot and `h:mm:ss` ticking each second in `--status-doing`, opening Work sessions                                                                               |

Project and review controls open the attached capability. Source text keeps its
natural width; controls wrap beneath it when they cannot fit beside it. Wrapped
planning values stay left-aligned.

Activating a metadata control does not begin a text selection, so its anchor
stays under the pointer while the popup opens.

### Images

An [image block](domain-model.md#images) sets its figure on the text edge above
the caption, at its natural size up to the measure and at most 70% of the
viewport's height, never upscaled. Its pixel size is known before the bytes
arrive, so the row does not jump when they do. On the dark canvas a figure takes
`--image-filter` and brightens on hover. The caption is the row's own text in
`--muted`; an empty caption shows nothing at rest, and Enter on the selected row
edits it.

Paste a copied image into a block, drop image files on a row, or choose Insert
image (`/image`, or Make… → Image…). An empty block takes the first image
itself; otherwise the images follow the block as siblings. Text copied with an
image wins, since Office copies a picture of its own text. Each gesture is one
undo step.

Clicking the figure opens the viewer: the image as large as the screen allows on
`--shell`, with the caption and Close on one line above it. Escape, Close or a
click beside the image fades it out and returns to the outline, with focus on
the figure's Open image button. The block menu's Image manager offers Open
image, Replace image… and Remove image, which keeps the caption as an ordinary
row.

Backspace at the start of a caption, or at the start of the row after an image,
selects the image row instead of merging; Delete at the end of a caption does
nothing. Enter at the start of a nonempty caption opens an empty row after the
image.

The mask editor turns an image into
[occlusion cards](domain-model.md#image-occlusion). It opens from the Image
manager (Draw masks… or Edit masks…), Edit masks in the viewer, Image occlusion
in the card menu, the Edit image masks command, and Edit card on an occlusion
card in Review. Like the viewer it takes the screen. The caption and Close sit
above a toolbar of three groups: the shape for new masks (Rectangle, Ellipse),
the mode (Hide one, Hide all), and Group, Ungroup, Area and Delete. Below the
image come the selected group's Hint and Answer fields, then a mono count such
as `2 cards · 3 masks` beside Cancel and Save. Masks are gilt and translucent
while editing, each marked with its group's mono letter.

- Drag on the image to draw a mask in a new group. Click a mask to select its
  group; Shift-click, or a long press on touch, adds a group. Drag a selection
  to move it, its corners to resize, and Alt-drag to copy a mask into the same
  group.
- Group merges the selected groups into the first; Ungroup gives each selected
  mask its own group. Area, then a drag, crops what the selected group's card
  shows.
- Delete or Backspace removes the selected masks, and the arrow keys nudge them
  by 1% of the image (5% with Shift). ⌘Z and ⌘⇧Z undo and redo within the
  editor.
- Escape clears the selection, then closes; with unsaved changes it asks Discard
  changes to these masks?, with Keep editing and Discard. Save is one undo step
  in the outline, and a refused save keeps the draft with its reason.

### Cards

[Cards](surfaces/cards-review.md) show their syntax quietly outside editing:
`>>`, `<<` and `<>` become →, ← and ↔ in `--faint`, and cloze answers carry a
dotted accent underline with the hint in their tooltip. Clicking places the
caret at the same source offset.

An atom gets a card face from its operator or cloze. Cards have no tag of their
own. The atom's tags decide its decks.

A block that makes cards takes a small outlined index card in `--faint` in place
of its bullet as soon as the syntax yields a card, template cards included. The
mark is drawn at the bullet's size. A task keeps its checkbox, and the mark
keeps the folded-children ring. Its badge reads `1 card · #arabic`, joins
several tags as `#arabic #vocabulary`, or reads `1 card · untagged` without
tags. Text tags and manual memberships both appear. The count opens Cards; each
tag opens its Review deck. Due and held counts follow when present.

Each card there shows its kind, front and, beneath it in `--muted`, the answer:
a cloze as the whole sentence with its answer underlined, a multi-line or list
answer as its lines joined by `·`. The state reads New, Due, In 6 days, Not yet
or Paused.

| Card state | Actions                                      |
| ---------- | -------------------------------------------- |
| New        | Not yet or Start                             |
| Reviewed   | Pause or Resume, and Reset with confirmation |

Start all appears when the cards include held ones, then Review.

Held cards leave Review, its counts and forecasts and keep their schedule;
holding is undoable. Malformed syntax is reported beneath the row once the block
is left or its text has rested for 1.5 seconds, politely rather than as an
alert. ⌘ on Review opens it beside.

Review's Decks header keeps New card and New deck beside the muted apparatus
line `Tag a card to make a deck. Save a deck for other filters.` A tag page's
Cards header offers Review for that tag deck. It uses the registry's card count
and is disabled with `No cards yet` when that count is zero.

### Conflicts and recovery

The warning badge opens both retained versions under the row. Resolution actions
use the shared hairline buttons; the badge and actions grow to the touch target
size on coarse pointers. Long unbroken text wraps inside the panel.

If a revision changed only because a block moved or was indented and its saved
text is unchanged, pending text rebases and saves automatically without a
conflict notice.

A reload can observe an earlier queued write from the same window before its
acknowledgment arrives. Recovery replays that frozen write and its later typing
in order, without treating the intermediate text as a conflicting edit.

In recovery banners, Details opens on its own full-width line beneath the status
and actions, rather than narrowing the explanation into a side column. Its
disclosure takes the shared pointer target size.

An offline reload shows the cached outline with queued edits applied and leaves
it editable. Service-only summaries can show Unavailable without blocking that
outline, and refresh when the connection returns.

Reopening the same browser profile recovers drafts left by closed windows. A
window still open retains its own queued edits; another window never replays
them on its behalf.

A change the workshop refused shows and copies the words it carried. Only a
change without words, such as a task date or a grade, keeps its raw record,
because that is all there is to recover.

Undo preserves another window's later text by patching only non-overlapping
regions. If the regions overlap, it skips that history entry and says
`Changed elsewhere; nothing to undo here`.

A tag page rename changes no member text. Undo restores the page title, and
every pill follows the live title by ID.

A version that sync kept beside a block sits under it, inset behind a hairline
at its left, under an apparatus label (`Fold's version, kept beside`). Use this,
Discard and Keep both follow as bordered buttons in the control font. Each is
one undoable step.

### Headings and selection

Headings are Piazzolla block styles at the h1, outline-h2 and h3 tokens, at the
heading-row weight. Typing `#`, `##` or `###` at block start sets the
corresponding heading and removes the prefix, preserving any text after it,
including text typed in one burst with the prefix.

Rows highlight on hover with `--hover`; selection uses `--selection` plus the
accent bar. While a range is selected, every row under a selected block takes
the same fill and bar, field values included, because those rows move, copy and
delete with it.

Shift-click on another row selects the range from the current row; Shift-click
inside the block being edited extends its text selection instead.

Non-Shift caret navigation, including modified arrows and Home/End, clears any
cross-row text range before the editor moves. A native text selection collapses
inside its row before an arrow can cross to another row; Shift navigation
retains the range's anchor.

⌘A in row-selection mode selects all visible outline rows. Backspace and forward
Delete remove a row range, and either removes a single selected row when Vim is
off.

Copy and cut act on a single selected row or range and include every descendant,
folded or archived, as indented plain text plus Tessera's structured clipboard
format. Plain text uses live tag titles and shows checkbox markers only for
tasks with a non-null status. Structured paste inserts intact subtrees at the
destination depth: copy creates new identities with task state, appointment
dates and card syntax, while cut within the same workshop restores and moves the
original identities, capabilities, planning and work or review history.

Pasting over selected rows replaces those rows and their subtrees in one undo
step. External HTML becomes native content, never stored markup: headings keep
their level (up to three), list items become nested rows, table rows keep their
cells separated by `|`, images keep their URL or alt text, and soft breaks stay
within their row. Markdown paste consumes heading, bullet, numbered-list and
task markers into native rows, headings and task states; fenced code keeps its
markers literal.

An external link keeps its target and caption as `[[https://url|caption]]`.
Pasting one HTTP or HTTPS URL over selected words in a single row wraps those
words as its caption rather than discarding them. Markdown `[caption](url)` and
HTML anchors paste into the same spelling. Tessera's structured clipboard data
takes precedence over external formats and retains its existing identity and
capability rules.

A paste without supported text, HTML or Tessera block data leaves the selection
untouched. A cut still saving in another window waits for a retry without
changing the destination; pasting the same cut after its move creates a copy.

Opening a page selects nothing, so no row lights up that you did not choose.
Journals still open editing their last empty block. ↓ or `j` then selects the
first visible row and ↑ or `k` the last. Other keys wait for a selection. Back
and forward restore the row you had selected.

An open that names a block selects it, and one that names a caret (Add atom,
Make card, Highlight and annotate) starts editing there.

Clicking blank canvas below the last row of a page or journal edits its trailing
empty block, or appends an empty sibling at the visible root when one is needed.

### Row mechanics

Settled by the 2026-10-02 audit; each rule has a document-layer test in
`web/src/document/outline-*.test.ts`.

Structural edits and paste keep the top visible row at its screen position, then
reveal the editing caret only if it would be outside the viewport. Both
adjustments settle as one scroll decision before the changed list height paints,
with caret reveal taking precedence even when source reading order moves the
edited row.

**Enter**

| Caret or block state                              | Result                                                                                                                                                                                                                                                           |
| ------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| End of a block with children                      | Inserts its first child, unfolding the parent to edit it                                                                                                                                                                                                         |
| End of a leaf                                     | Inserts a sibling after it                                                                                                                                                                                                                                       |
| Start of nonempty text                            | Inserts an empty block above. The original block keeps its id, children, capabilities and caret in its text. At a zoomed root the empty block is its first child.                                                                                                |
| Mid-text                                          | Right part moves to a new block; original id stays on the left                                                                                                                                                                                                   |
| End of a multi-line (`>>>`) or list (`>>1.`) card | Starts its first answer line as a child                                                                                                                                                                                                                          |
| After a task, including a split that divides it   | New block is a fresh todo without planning facts                                                                                                                                                                                                                 |
| Empty, childless todo                             | Removes the checkbox to leave the list and retains the caret                                                                                                                                                                                                     |
| Empty, childless field value outside filling mode | Removes the value and inserts an empty sibling after its field entry, with the caret there, even when it was the sole value. A zoomed field entry or value keeps normal Enter inside its subtree. Filling mode instead leaves for the owner's next ordinary row. |

Each split and its new task, or exit from a field value, is one undo step. Empty
tasks in other states or with children follow the task Enter rule and keep their
original status and planning facts. Enter never cuts a `[[reference]]` or
`#tag`: with the caret inside one, as in a query kept with Escape, the split
falls just after it. A selection reaching into one replaces the whole token.

Tag normalization receipts rebase queued structural text and caret boundaries
before the next save, including restored snapshots, undo history and outbox
replay; finishing a tag and immediately continuing on the next row preserves
both rows. A remembered outline caret follows rewrites made while its editor is
closed, so Enter or `i` resumes at the same authored boundary rather than inside
a tag ID.

Caret navigation and block splits stay on extended-grapheme boundaries.
Backspace and forward Delete remove the same whole user-perceived character,
including combining marks, emoji modifiers and conjuncts.

Continuous typing over a selection, including one across blocks, is one undo
step that restores its text and block boundaries.

**Backspace**

At the start, Backspace merges into the previous visible row (a sibling's last
unfolded descendant, never a folded hidden row); the merged block's children
follow it. A first child with no previous sibling outdents instead.

On a row that merging would strip of a capability or its history, it acts on
that first:

| Row                                                                          | Result                                                                                                                          |
| ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| Empty and childless                                                          | Deleted; caret moves to the end of the previous row                                                                             |
| Todo with text                                                               | Loses its task state; next Backspace follows the plain rules                                                                    |
| Project, relation, perspective, question or assessment with text or children | Loses that capability, one per Backspace, as its Remove action would; undo restores it, with any acceptance the removal cleared |

Rows whose only protection is history, such as reviewed cards, still refuse to
merge while they have text.

Headings likewise drop their style first. Backspace straight after a reference
or a bracketed tag pill (`#[[id|Title]]`, `#[[Title]]`), or Delete straight
before one, removes the whole token; undo restores the original caret. Inside a
`[[query]]` still being typed, inside a tag's exposed source, or at the end of a
bare `#word` tag, both delete one character.

**Delete, arrows and tree commands**

- Delete at the end joins the next sibling, appending its children in order. At
  a zoomed root it does nothing, so it never merges a sibling outside the zoomed
  subtree.
- Arrows at a visual row boundary cross to the neighboring row keeping the
  screen column, including across field gutters. Bidirectional text uses the
  editor's visual movement, not logical string endpoints, to find that boundary.
  The pane retains the preferred column through shorter rows and editor remounts
  until another key, a pointer action or a text edit resets it. Escape keeps the
  caret offset so the next Enter or `i` resumes there.
- Indent, Outdent, Move up and Move down act on the selection's roots with
  their subtrees. None can move the zoomed root or leave its subtree. At a
  boundary the menu explains why the command is unavailable. Its shortcut
  does nothing and adds no history entry. Outdent lifts each selected root
  relative to its own parent and leaves the following siblings under that
  parent. Move up and Move down require roots with the same parent. A multi-row
  selection survives the command and its undo or redo.
- Outdenting a single empty, childless todo without planning facts, as Enter
  leaves after a task, keeps it a todo only when it lands below a task. Below a
  plain line it becomes a plain line in the same undo step, so a heading typed
  after a task list is not a task.
- Delete of a subtree selects the previous visible survivor. Folding a
  descendant selects the folded parent. Zooming out selects the block being
  left. A hidden or remotely deleted edited or selected row selects the previous
  visible survivor, or the next when none precedes it, and keeps outline
  keyboard ownership.

**Capability identity**

Capability identity stays on the original block through moves, end splits, undo
and restoration. A merge cannot remove an active task or project, a block with
completion or work history, or reviewed cards. A block that was a task and has
no history merges like any other. Deleting is allowed. An interior split cannot
divide active card syntax. Moving reviewed syntax onto a new source identity is
also refused.

## Keyboard language

Three layers, each reaching the same actions as the palette and the block menu:
typed triggers, chords and the leader.

### Typed triggers

Typed triggers act in block text. Each character means one thing, opens a picker
at the caret, and Escape keeps it as text. References, inline code and field
shorthand never open one.

| Trigger                                           | Means                                                                                                                                                                                          |
| ------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `[[`                                              | Reference to a page, field or block                                                                                                                                                            |
| `((`                                              | On an otherwise empty row: Quote, a frozen [quote](domain-model.md#quotes) of an atom and its subtree. Inside other text: Atom reference, searching atoms only                                 |
| `#name`                                           | Tag: picks a registered tag or creates one; built-in tags add their behavior                                                                                                                   |
| `@`                                               | Schedule or deadline on this atom, without a checkbox: `@fri` schedules, `@by fri` or `@due fri` sets a deadline; Tab flips the field, Enter picks. `#task`, `/Todo` or ⌘Enter adds a checkbox |
| `/`                                               | Every atom verb: tags, fields, statuses, schedule, deadline, priority, repeat, clock, project, headings, references, cards                                                                     |
| `name::`, `::` at block start                     | Field entry; `::` alone picks the field                                                                                                                                                        |
| `[]`, `#`                                         | Todo, heading; on a line that is already a task, `[]` just disappears                                                                                                                          |
| `>>`, `<<`, `<>`, `>>>`, `>>1.`, `;;`, `{{c1::}}` | Cards; ⌘⇧C wraps the selection in a cloze                                                                                                                                                      |

#### References

`[[` and `((` close their pair as in Roam and Logseq, and a typed closer steps
over the paired one. Selecting text and typing the pair surrounds that text,
with the caret before the closer. The picker opens under the opening brackets
and stays there while the query grows or shrinks. It closes as soon as the text
no longer holds an open query, however that text changed.

The open `[[query]]` is tinted in the accent until a choice replaces it with a
reference. The picker searches the whole bracketed query, including any text
after the caret, and a choice replaces all of it. Unmodified Enter or Tab picks,
including when pressed before results arrive; modified chords keep their editing
actions. Shift+Enter closes the picker and inserts its newline after a paired
reference, never inside the query. The block being edited is never offered.

Accepting a reference freezes that query and moves the caret into the following
prose before its lookup or page creation finishes. Typing and Backspace continue
in the retained editor; Escape can leave editing without revoking the accepted
target or absorbing the continuation into its title.

Enter accepts a selected Quote before its snapshot lookup finishes. An immediate
Escape leaves editing without canceling that choice; a later edit to the same
row instead keeps the authored text and reports why the quote could not be
saved.

The caret lands after the reference, with a space when a word or the end of the
block follows. Punctuation or a space typed next takes that space's place, on
phone keyboards too. Backspace in an empty `[[]]` removes both pairs. A query
that names no page or field exactly offers Create atom after the matches, except
an ISO date, which only offers its existing journal.

`[[Title]]` typed by hand, or kept as text with Escape, links the one page whose
title or alias is that name once the block is left. The typed wording is kept. A
name two or more pages share stays unlinked and is marked. See
[Aliases](surfaces/notes.md#aliases). A name no page has creates the page. A
date only links a journal that already exists.

A hand-typed reference spanning lines or containing a nested `[[opener]]` stays
wholly literal, including its inner brackets. Name normalization never removes
authored newlines.

#### Types

`#` at block start or after whitespace opens a tag picker under the hash. A bare
hash offers Task, Question, Project and Source first with their glyphs, then
existing tags. Typing searches the same pages as Add tag and offers Create tag
for a new name. Enter or Tab inserts `#[[id|Title]]` for an existing page,
followed by a space, even if the matches are still loading. Prose typed
immediately afterward stays outside the accepted tag. A new tag or a built-in
without a page uses `#Title`, or `#[[Title]]` for a name with spaces or
punctuation, until the save normalizes it.

Escape keeps the text. Pills read the live title by ID, falling back to the
alias and then the ID in faint ink when the target is gone. A rename changes the
pill without changing the member's text.

`#`, digit-only hash words, repeated hashes, URL fragments, references, code,
card/cloze syntax and field shorthand do not open the tag picker; `#` at block
start still makes a heading. `/Tag` inserts a bare hash and opens the same
picker.

A tag being typed is not saved until the word is finished: a space or Enter, a
choice from the picker, blur, or the caret leaving it. An idle pause never
canonicalizes a tag token while the caret is still inside it. Until then no type
page or sidebar row appears, so typing `#phil` slowly never shows `p`, `ph` or
`phi`; the text is already kept for recovery.

A page made for a tag or by Add tag goes away again once no tag, manual type or
link uses it, unless it was edited, gained content or is named by a saved query.
Undo retains its exact deletion ticket; Redo restores that same page before
restoring its member text, and the restored page is then retained.

#### Field shorthand

`name::` reads as a field label while it is typed: the field icon, the name in
`--muted`, and a tinted hint at the end. A name no field has reads New field,
then New number field or the kind its value suggests once one is typed. A known
field shows its kind until a value is typed. Leaving the first value of a field
just made this way sets that kind and shows a notice, such as page count is now
a number field, with Undo.

Leaving a value on a tagged block may instead show the template offer, such as
strength is on another #proposition too, with Add to #proposition and Not now
buttons. It names the tag as the block spells it. An offer stays while you keep
typing, because it has no Undo to compete with the outline's. Add replaces it
with a notice that has Undo.

New tags and first uses have a quieter receipt under the saved block, in the
register's apparatus: `#arabic is new · Add fields · Open`,
`a card · tag it to put it in a deck`, and
`a field · its tag can carry it as a template`. Each hint appears once per
workshop, each new-tag receipt once per tag, remembered across reloads on this
device. They wait until the block is no longer being edited and disappear when
typing resumes in any outline block. Add fields opens the tag's expanded
template editor beside its first member; Open goes to the tag page. These
receipts do not change the template offer's two-member threshold or dismissal
rules.

Space straight after `::`, or Tab anywhere in the name, makes the entry at once
and puts the caret in its value; leaving the block converts it as before. `::`
at the start of a block opens a field picker listing each field with its kind
and Create field for a new name, and picking makes the entry the same way.
Conversion, including its first empty value, is one undo step.

The picker puts the owner's missing template fields first, in template order,
and fields the owner already has last. A choice field's value offers its options
as you type, with Add option for a new one. A new date entry opens the date
picker for its value, and a new relation entry opens the relation picker.

#### Slash commands

`/` matches titles and aliases (`/due` finds Deadline, `/h1` Heading 1) and
shows each row's faster key, so the menu teaches the chords. `/question` finds
Make question rather than Card; `/link` finds Reference rather than Copy
reference.

A slash command removes its `/query` before it runs; syntax rows such as
Reference and Cloze replace it with their syntax and leave the caret inside.
Reference uses the same paired `[[]]` query as typing `[[`. Planning commands on
a plain block make it a todo first.

The Cards rows are Card, Reverse card, Reversible card, Multi-line card, List
card and Cloze. On an empty block a card row leaves the operator after the
caret, so the front is written first; a block that already has an operator keeps
it. Image (`/picture`, `/figure`, `/screenshot`) opens the file chooser for
Insert image.

#### Cloze

Make cloze (⌘⇧C, in the palette) wraps the selected words of one block in the
next numbered cloze, leaving surrounding spaces outside it; with no selection it
inserts an empty one at the caret. It refuses a selection that touches an
existing cloze, a reference or code, and a block that already has a card
operator, and says why.

### Chords

Chords are for what happens constantly. ⌘ acts on the current block:

| Chord   | Action                                                   |
| ------- | -------------------------------------------------------- |
| ⌘Enter  | Toggle todo and done                                     |
| ⌘⇧Enter | Open the status menu                                     |
| ⌘.      | Zoom in                                                  |
| ⌘⇧.     | Zoom out                                                 |
| ⌘⇧T     | Open the table                                           |
| ⌘B      | Wrap or unwrap the selected text in bold while editing   |
| ⌘I      | Wrap or unwrap the selected text in italic while editing |

⌃⇧ is shell navigation. ⌥↑ and ⌥↓ move blocks. No ⌥-letter chords: on macOS they
type accented letters.

Insert newline and Split block are available in the palette only while editing a
block. In Vim, plain `u` invokes workshop undo only in normal mode with no
pending command; visual `u`, modified keys and pending commands stay with Vim.
Completed Vim commands and insert sessions have separate undo groups.

### Leader

Space on a selected row, or in Vim normal mode, opens a menu of single letters.
Unavailable actions stay listed with their reason.

| Letter | Action                                                                                            |
| ------ | ------------------------------------------------------------------------------------------------- |
| `t`    | Status                                                                                            |
| `s`    | Schedule                                                                                          |
| `d`    | Deadline                                                                                          |
| `p`    | Priority                                                                                          |
| `r`    | Repeat                                                                                            |
| `w`    | Clock in or out                                                                                   |
| `o`    | Make project or open its controls; on a journal day, make the block a project page                |
| `q`    | Make question; make answer beneath the nearest question, or open the menu of an existing question |
| `v`    | Make or remove perspective                                                                        |
| `c`    | Add card                                                                                          |
| `z`    | Zoom in                                                                                           |

`c` opens the card kinds:

| Letter | Card kind       |
| ------ | --------------- |
| `c`    | Card            |
| `r`    | Reverse card    |
| `b`    | Reversible card |
| `m`    | Multi-line card |
| `l`    | List card       |
| `z`    | Cloze           |

`Space c c` makes a forward card.

## Popups and feedback

Floating layers open below the element or caret that opened them, with a 4 px
gap. They are start-aligned unless the anchor is in the right half of the pane
it sits in (the viewport's, outside any pane), flip above when below is too
short, are clamped to that pane and the viewport and never cover the anchor. A
menu flips whenever only the space above holds all of its items and uses the
available vertical space before scrolling, rather than an arbitrary fixed height
cap.

Fixed forms opt into intrinsic-height fitting and choose the larger space when
they cannot fit below; growing result lists keep the stable-placement policy,
and a picker stays below when the space there holds its input and a few rows,
scrolling the rest, flipping above only when below cannot hold that and above
has more room.

Escape closes the topmost popup only; a menu drilled into a page steps back one
level first. Every way of closing (Escape, a pick, Cancel, Tab, a click outside)
returns focus to the control that opened the popup, however it was opened, so
the keyboard resumes where the user acted. A field or editor that held focus
when the popup opened comes first (completions and value pickers return to the
text being typed), and so does the target a closing popup would have returned to
when another popup chains from it. A popup that never took focus leaves focus
alone. When the trigger has been replaced, the pane's keyboard owner (title
field, live editor or outline) is the last resort, or an open modal dialog's
first control.

Closing retires the panel's input handlers immediately. An inert,
accessibility-hidden visual remains for the brief exit animation. A transparent
shield absorbs a double tap on a menu row in its original area until the exit
ends, so it cannot reach the surface underneath. A press on a scrim or outside
the popup raises no shield, so the next tap works at once. The rest of the
screen, focus and keyboard handling stay available. The retired panel has no IDs
and cannot steal focus from a successor popup. Reduced motion removes it
immediately.

Popups are light or modal. A menu, listbox, picker or preview is light: Tab
leaving it closes it and the key carries on from the opener, and an editor keeps
typing beside it. A sheet, a creation slip, and a dialog placed at the top or
anchored to the page body are modal: they set `aria-modal`, wrap Tab inside,
mark the page behind them inert and hold focus on their own panel until a
control inside can take it. A press outside a modal popup dismisses it and goes
no further: focus returns to the opener and nothing beneath is clicked. A menu
or listbox shown as a sheet is modal too. On a phone the slip's Kind menu and
Atom picker open inside its sheet, and Escape closes one, returning focus to its
trigger, before it closes the sheet.

A form holding typed input is dirty. A press outside leaves it open, and its
opener neither takes focus nor reopens it. Escape and Cancel still close it. The
card composer, deck editor, creation slip and Add to library keep their text
after Escape and offer it at the next opening. Saving ends the draft, and so
does Cancel in the first two. The composer keeps a draft for each highlight it
was opened from, and the slip keeps one for each kind and destination. A popup
whose trigger is re-rendered or removed keeps its last place and its typed
input. Only one that was never placed closes.

A popup follows its anchor frame by frame, through scrolling and any layout
shift such as a sidebar glide or a pane resize, and keeps the side it first
opened on, so drilling in, typing or growing never jumps it across. It closes
once its anchor has scrolled wholly out of its pane, scroller or header. One
opened already off screen still shows. A panel wider than its pane is held
inside it. A list anchored to a caret clips and scrolls on the side it chose
rather than covering the caret. Content that arrives late (rows, a form's
fields) is measured before the popup shows, so it enters at its final size.
Clicking the opener again closes the popup instead of rebuilding it, and an
opener that can expand carries `aria-expanded` and, while open, `aria-controls`.

Bottom sheets share a grab area and an accessible Close button. Dragging
downward from the grab area dismisses the sheet, and a release short of the
threshold glides it back. Dragging within its contents keeps the content's own
scrolling behavior. A sheet dims the page behind it with a scrim that fades in
and out with the sheet, and a press on the scrim dismisses it. With
`scrim={false}`, the page stays undimmed for a sheet that edits what lies behind
it. The page stays inert, and a press still dismisses the sheet.

On a phone (below 600 px, coarse pointer) a sheet floats 8 px in from the
screen's left, right and bottom edges with a 34 px radius, rises from below over
`--motion-ui` and leaves the same way. Its head is one 44 pt row under a 36 × 5
grabber: an optional `title` centered in Piazzolla and a 44 pt Close circle, a
cross in `--ink-wash`, 12 px from the sheet's edge whatever padding the surface
gave its body. Without a `title` the body names itself. Tablets and narrow
desktop windows keep the docked sheet and its Close word.

### Shared popup patterns

- **Menu:** 28 px desktop rows with a label and shortcut at the right; an icon
  column is reserved whenever any item has one. Cleaned action menus use
  hairline dividers and keep danger last. Piazzolla titles have Close; a
  drill-in replaces the rows with its title and Back, including ArrowRight to
  enter and ArrowLeft or Backspace to return. A drill-in glides the box to the
  new page's width and height over `--motion-ui` while the pages cross-fade, and
  Escape steps back one level before it closes the menu.
- **Menu focus and size:** a menu opens on its current choice, or its first
  working row, which is its one tab stop, and Tab closes it and hands focus back
  to its opener. Context is at most two apparatus lines. Dedicated selectors may
  retain section labels. Existing information headers remain above root rows,
  with their buttons in the arrow-key order.
- **Phone menu:** below 600 px with a coarse pointer a menu is a glass pull-down
  anchored at its button. A sheet requires the caller to ask for
  `placement="sheet"`. Rows are 44 pt, with the label first and the glyph
  trailing. A trailing `…` is dropped from labels, a drill-in row shows only its
  chevron, and rows are separated by inset hairlines. A group divider is a band
  of `--ink-wash`, and danger sits last in `--danger`.

  It has no title, Close or context header: a caller passes `caption` for the
  one gray line that says what the rows act on when they cannot say it
  themselves, and a drilled-in page puts its title on a Back row. No row is
  focused on opening, since a finger lights a row only while it presses; the
  keyboard still gets one tab stop, the gilt edge and the arrows. A row with
  `palette` is a segment strip of 44 pt icon buttons (Outdent, Indent, Up,
  Down), left and right moving between them.
- **Row context menu:** a long press of 450 ms on a row (`longPress`, touch
  only) gives a medium haptic, dims and blurs the page behind, lifts a copy of
  the row, frozen as it stood, as a leaf at its own place, and opens the menu
  under it, or above it when there is no room (`openContextMenu`). A press on
  the backdrop, Escape or a choice closes it; scrolling or moving past 10 px
  before 450 ms cancels the press, and a press that opened a menu is not
  followed by a click. A row with a context menu offers the same actions in its
  ⋯ menu.
- **Picker:** an input on top and 28 px rows below. Arrows move, Page Up and
  Page Down move a page of rows, Enter picks, typing filters, the mouse hovers
  to highlight. Home and End edit the query; with Ctrl or ⌘ they jump the list.
  Find and Commands reverse this: plain Home and End jump the list.
  Rows and the cursor survive a refresh: the list dims instead of blanking, the
  cursor stays on the same row, and a new query starts at its first result.
  Chips before the input show steps already chosen. Optional apparatus section
  headings group results without entering the keyboard selection order. Used by
  the palette, reference completion, Add tag, Add condition and the time zone.
- **Form:** compact labeled controls with an optional 17 px Piazzolla title
  (`--text-h3`, the menu head's size) and an action row. Fixed forms fit their
  content; a date picker's footer remains visible when its body must scroll, its
  calendar keeps one tab stop that follows the month shown, and on the cover
  screen it is a bottom sheet that does not raise the keyboard.
- **Confirm:** 13 px body text and two buttons.
- **Preview:** a read-only card for a reference's target; see
  [Reference previews](#reference-previews).

| Surface                                                                               | Shape                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Placement                                                                                                                                                                                                                                                                                                                                     |
| ------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Find or create: pages, blocks and explicit page creation; `>` finds commands          | Picker, one line per hit with the page path in meta size; Tab drills into children                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | Below the global search trigger, 560 px                                                                                                                                                                                                                                                                                                       |
| Dedicated command palette                                                             | Picker, grouped by action section, with shortcuts; disabled reasons appear on the selected row and remain available to assistive technology                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | Top center, 560 px                                                                                                                                                                                                                                                                                                                            |
| Keys and syntax (⌘/, `?` with an outline row selected, Commands, the Mac's Help menu) | Two registers under tracked-capital WRITE and PRESS rubrics: atom syntax, including `#task`, `#question`, `#project` and `#source` with their behavior; `@` only schedules. Every bound command follows in registry order. `?` inside an editing atom keeps Vim's backward search. Bindings hide with `kbd` on coarse touch screens                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    | Top center, 820 px; one column below 720 px; a bottom sheet on the cover                                                                                                                                                                                                                                                                      |
| [Creation slip](surfaces/journal.md) (⌘E / ⌘N)                                        | Apparatus action/destination rubric, then `#task`, `#question`, note, card and `#source`. More lists the other registry tags with glyphs. Into segments precede the body; index and table requests lock their tag                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | 560 px, anchored with a trigger and top-centered without one; on the cover a floating sheet with a Close circle, the title New and an Add stamp, and Kind and Into segments under the line                                                                                                                                                    |
| [Card composer](surfaces/cards-review.md#card-composer)                               | Front and back under an apparatus rubric, the front in the display voice, key hints and Create on a hairline                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | Below its trigger, 560 px; top center without one; a bottom sheet on coarse pointers                                                                                                                                                                                                                                                          |
| `[[`, `((`, `#`, `name::` completion and Add tag                                      | Picker; `#` rows show the registry's glyph and list built-in tags without a page after matching pages                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Below the opening brackets, the caret or the block                                                                                                                                                                                                                                                                                            |
| New tag's Add fields                                                                  | Expanded template editor, sharing the tag page's field controls                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Below the receipt line, 560 px, fitted to its content                                                                                                                                                                                                                                                                                         |
| `@` dates and `/` commands                                                            | Picker without an input; the block text is the query, sections label `/` rows, faster keys at the right; Text offers Tag (`#`) and Field… (`::`), which opens the block's Add field picker                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Below the token                                                                                                                                                                                                                                                                                                                               |
| Leader, status and priority menus                                                     | Menu; leader letters at the right and pressed directly                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | Below the row                                                                                                                                                                                                                                                                                                                                 |
| Add filter                                                                            | Picker in three steps: field, condition, value; Backspace on an empty query steps back                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | Below its trigger                                                                                                                                                                                                                                                                                                                             |
| Block menu                                                                            | Routine actions, Move drill-in, present-feature managers, Add field and Make chooser                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Below the handle; a pull-down on coarse phones                                                                                                                                                                                                                                                                                                |
| Atom actions                                                                          | Titled Menu with page context, full ID, Copy ID and Created; Description, Make and Appearance drill in with Back                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | Below its trigger; on coarse phones a pull-down without title or Close in groups (View, Copy reference, Show in table, Pin; Rename, Merge, Description; Add field, Tags; Make, Appearance; Info; Delete on atoms you made, never on a journal day), whose drill-ins take a Back row and whose Info row opens the ID, Copy ID and created date |
| Atom actions                                                                          | Titled Menu with the existing note header; Open, File under, Rename and Delete, then More for Merge and Copy reference                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | Below its trigger; a pull-down on coarse phones                                                                                                                                                                                                                                                                                               |
| Source actions                                                                        | Edit details, Copy citation key, Collections…, Export…, Source settings… and Delete source last; drill-ins replace rows with a header Back                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | Below the trigger; a pull-down below 600 px with a coarse pointer                                                                                                                                                                                                                                                                             |
| Field entry                                                                           | Open field definition, Definition…, Templates… when an owning type exists, Remove from this atom last; Format, Hide, Role and Counts as drill into Definition                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | Below the field name; a pull-down below 600 px with a coarse pointer                                                                                                                                                                                                                                                                          |
| Workshop, layout, pill, column, view, sort and field kind menus                       | Menu                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Below their trigger                                                                                                                                                                                                                                                                                                                           |
| Delete atom                                                                           | Confirm                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | Below its trigger                                                                                                                                                                                                                                                                                                                             |
| Reference preview                                                                     | Preview, 380 px                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | Below the line of the reference under the pointer, or the reference at the caret                                                                                                                                                                                                                                                              |
| Atom backlinks                                                                        | Each referring block with its page breadcrumb, parent and children, and an Open beside glyph on hover; `--measure` wide                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | Below the row's reference count                                                                                                                                                                                                                                                                                                               |
| Notice / Undo toast                                                                   | One shell notice at a time, with up to two actions such as Open and Undo; eight seconds, paused under pointer or focus. Page deletions use the same surface. An outline's local notice still owns that pane's ⌘Z until a newer edit returns Undo to its document                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | Bottom center; on a phone a 52 pt glass capsule 12 px above the tab bar (above the sync row when it shows, near the bottom edge while reading, reviewing or typing), whose action closes it so it keeps no ✕                                                                                                                                  |
| Sync status                                                                           | An icon-only button after the Tessera wordmark wherever a hub has paired devices or a copy has a Mac. Shape and color together: an 8 px filled circle in `--status-done` for synced or sending (`ok`); an 8 px hollow ring with a 1.5 px `--warning` stroke for unreachable or review (`wait`); a 7 px square rotated 45° in `--danger` for version mismatch, forgotten or retired (`act`). Glyphs remain static. On pointer devices, hover after 350 ms or keyboard focus shows a slip: the state in the apparatus, colored `--text`, `--warning` or `--danger`, then a short hint in muted sans. The slip has no controls and hides on leave, blur, Escape or an open summary. Click or tap opens the summary; coarse pointers never show the slip. On the cover screen a row above the bottom nav shows only `wait` or `act`, with the same glyph, label and detail | Global rail's left, immediately after the wordmark; above the bottom nav on the cover screen                                                                                                                                                                                                                                                  |
| Sync summary                                                                          | Device → Mac register over the state's title, one or two sentences naming the side that is behind or what to check, the one fixing action (Download page on the Mac and GitHub releases, Try again or Sync now, Pair again, Download the workshop again) and `Settings › Devices`, which opens Settings with that device expanded. The top bar uses `--danger` for `act`, `--warning` for `wait`, and no bar for `ok`, clear of the pointer                                                                                                                                                                                                                                                                                                                                                                                                                            | Under the mark, left-aligned, 380 px with its pointer under the glyph; a bottom sheet on touch                                                                                                                                                                                                                                                |
| Phone setup                                                                           | Where is your workshop? with two choices: Use my Mac's workshop (Scan code or Type code, then the Mac's address and code) and Start a workshop on this phone. Pair again shows only the first, with the address filled in. Pairing is a sheet that cannot be dismissed, with the Mac's name over an indeterminate bar                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | Top center, 560 px; on a phone a floating sheet with an eyebrow, a Piazzolla title and leaves, the way back a 44 pt circle; on first run                                                                                                                                                                                                      |
| Save state                                                                            | Says Saving… only when a save takes longer than a second                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | Pane header, never a toolbar or a row                                                                                                                                                                                                                                                                                                         |
| Loading notices                                                                       | Only after 300 ms, so fast reads show nothing until the content arrives                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | In place of the content they precede, in the pane or section that is loading                                                                                                                                                                                                                                                                  |

A block menu acts on the row whose handle opened it, even within a larger
selection. Explicit multi-row actions such as move, indent and delete still act
on the selected roots.

Refreshes after a commit keep the current content on screen and swap in only
what changed. An index opened again shows its last read at once.

Native `<select>` is never used; a bordered menu button or a picker replaces it.

### Reference previews

Resting the mouse on a `[[reference]]` for 350 ms opens a slip in the outline,
editor or another reference-rendering surface. Moving to another reference while
a slip is open takes a third of the delay; a 200 ms grace period covers the gap.

| Target               | Preview                                                                                                                     |
| -------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| Page                 | Breadcrumb, 24 px Piazzolla title, 16 px gloss, existing type/source/task/project metadata, and perspective/backlink counts |
| Page without a gloss | Short prose preview, with actual field values as a fallback for field-only pages                                            |
| Block                | Retains its parent, highlighted target and first descendants                                                                |

The footer uses Plex for Beside and Open (Go to block for blocks), mono for
counts. On touch, holding a reference opens its slip without navigating; tapping
still opens the page. Touch input does not open hover slips.

Pin or ⌘ keeps the slip open; Unpin restores its compact form. A pinned page
lists its actual [attributed perspectives](surfaces/perspectives.md), with
sigla, holders, gists and inline shape glyphs. Selecting a holder expands
authored prose, or opens the original perspective if there is no prose to
expand.

Open perspective and source links preserve access to the original outline.
[Compare perspectives](surfaces/perspectives.md) opens the subject's sheet.
Pages without perspectives keep their prose preview. Bodies scroll within
`--preview-body-height`. Unpinned block previews fade only when clipped.
References inside a slip open stacked slips.

⌥Space opens the reference at the caret or the focused reference. Enter opens
it, and Escape closes the topmost slip. On a focused reference outside the
editor, ⌘Enter opens it beside. Inside the editor ⌘Enter stays the capability
toggle. Opening does not steal focus. Focused slip controls retain native
keyboard behavior. Deleted targets and failed requests have explicit notices.

## Quotes and backlinks

### Quotes

A quote row reads as cited text, not as a link. The frozen rows sit behind a
hairline left rule in Piazzolla at the quote size, muted, indented by depth
without bullets, like the outline at rest. A final faint apparatus line
`… truncated at capture` marks a snapshot cut at its limit.

One apparatus rubric line follows: `QUOTE` in tracked capitals · the source's
page as an accent link (⌘ opens it beside) · the capture date in mono in the
workshop's time zone. When the source has moved on it adds `Source changed` and
`Update`; when the source is gone it reads `Source deleted` and offers no
update. Clicking the frame edits the row, which exposes the raw `((ID))`.
Children of a quote row are ordinary blocks, for annotating the quote.

A `((ID))` row without a snapshot shows the target's live text in the same frame
with `Capture quote`, or `Unresolved quote <ID>` when the target is gone.
Elsewhere, in backlinks, breadcrumbs and search, a quote row reads as a
tracked-capital `QUOTE` rubric followed by its target in the quote face. Copying
a captured quote as text writes its frozen rows as `>` lines.

### Backlinks

Below the outline, Backlinks is open by default and counts every distinct
referring block, including references to the page's own blocks. Groups follow
the referring page, newest first, under an apparatus heading, the page title,
that opens the page, with the group's count at the right. Each source shows its
live text, opens at the block on click (⌘ opens beside), and has a disclosure
that shows its parent and up to six descendants from the live page. An Open
beside glyph appears at the right of the row under the pointer or in focus, and
always on touch screens; related blocks follow the same pattern. A source that
names one of this page's blocks only through an alias adds a faint apparatus `→`
line naming that block, which zooms to it. Load more fetches the next hundred.

Blocks on the page with incoming references carry their count as a faint mono
numeral in the outside right rail, where it cannot shift text or the editor. It
opens the Atom backlinks popup.

A relation's target shows a quiet meta line beneath its row, or beneath a page's
title: `← qualifies` and its owners' labels, one group per field, after any
argument line. Each label opens its owner where it is written, and its title
names the owner's page. A field with more than three owners shows three, then a
+N more button.

Unlinked mentions follows, collapsed and fetched only once opened. Each mention
shows its breadcrumb as a tracked capital link, its text with the matched title
or alias highlighted, and Link, which turns the first whole-word match into an
aliased reference keeping the original wording. The edit belongs to the source
page's undo history.

## Icon

The app icon carries the workshop's central idea and its material. The idea is
multiperspectival notes: one subject held in distinct attributed perspectives,
with the source beside what you think of it; see
[perspectives](surfaces/perspectives.md). The material is clockwork gold, the
brass of an instrument: rings, rules and beveled facets drawn in a few flat gilt
tones. No glows and no multi-stop metallic gradients.

### Direction

Gold smalti. Byzantine mosaicists set gold tesserae at slightly different angles
so each catches the light differently; that is the multiperspectival idea in
material form.

The icon is a ring of twelve hand-cut gold tiles, each split into a lit and a
dark facet at its own angle, around the oculus (ring and dot) with a wide gap so
it never reads as a target. One parchment tile is lifted out of the ring at one
o'clock and tilted 18°: a piece taken up to be looked at from another angle.
Midnight ground only for now.

The source is `crates/tessera-desktop/icons/icon.svg`; desktop PNGs, the `icns`
and the Android launcher icons are rendered from it, Android as a mark-only
adaptive foreground on a midnight background.

### Grounds, family and legibility

- Orrery midnight (`--shell`) first. Oxblood (`--desk` #290401) waits until the
  mark is settled.
- It belongs with the wordmark's oculus and the place glyphs, which are drawn
  from circles and rules with an optional filled hub.
- One silhouette that still reads at 32 and 16 px, on white and on near-black.

### Misreads to avoid

- Safari's compass: a ticked ring with a needle or pointer; the dial variants
  were judged too close.
- A gear: reads as Settings.
- A bullseye or target.
- A letterform (H, T).
- A camera iris.
- A loading spinner.
- A slash through a ring: reads as prohibited.
- Atom-like crossed ellipses.
- Three-way symmetric spokes.
- Puzzle pieces.
- A shipping box.
- A stack of photos.

### Explorations

Rounds live in `~/artifacts/tessera/icon-2026-10-10/`.

<!-- "tessera" below is the Latin common noun, not the app's name. -->
<!-- vale Vale.Terms["tessera"] = NO -->

| Round   | Exploration                                                                                                             |
| ------- | ----------------------------------------------------------------------------------------------------------------------- |
| 1       | Mosaic, oculus, tessera hospitalis (a token split between two holders) and split oculus                                 |
| 2       | Orrery arms, dial with an alidade, faceted tessera, three-metal oculus, sight lines and split oculus on both grounds    |
| 3       | Left the compass behind for an isometric cube (a tessera is also a die), a parted hospitalis tile and overlapping tiles |
| 4       | The faceted tessera was on the right track but not distinctive, so the tessera became gold smalti                       |
| 5 and 6 | Refined the ring with one tile lifted                                                                                   |

<!-- vale Vale.Terms["tessera"] = YES -->

## Decisions

1. Three voices: Plex for writing and labels, Piazzolla for publication,
   Berkeley Mono for figures. Orrery palette. Density: 28 px rows.
2. Handle and fold in a gutter outside the measure; bullets inside it, filled.
3. ⌘ (Ctrl off Apple keyboards) is the one "open beside" modifier; Shift
   selects.
4. Fields, Settings, tables and views are panes, not dialogs.
5. Pills are hue-tinted at meta size; bullets stay neutral.
6. [Tables](surfaces/fields-tables.md) divide rows, not columns; the title
   column is sticky.
7. A permanent global rail owns workshop-wide actions; pane headers own document
   actions.

## Open

- Type hue assignment: by a stable hash of the type title, or chosen per type
  and stored on the type page.
- Whether single-value field rows should also fold into the parent block's line.
- Direct drag resizing and workshop-shared column presentation; the current
  title-width control is pane-local.
