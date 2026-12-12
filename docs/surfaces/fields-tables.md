# Fields, types and tables

Fields defines the workshop's fields and type templates. Tables show a query as
rows: a type's members or a saved view.

Tokens, shell and shared popup patterns are in [design](../design.md).

## Fields register

The Fields row closes the Index's Notes shelf, with the field glyph and a live
definition count. It opens the global register and reads selected while that
register is active. The Index directory has the same row. Fields is not a tag or
a choice in kind pickers; it has no separate sidebar foot button. Commands,
menus and field breadcrumbs still open the register.

Fields opens a searchable register with Name, Kind, Used by and Templates
columns. The heading, toolbar, table and footer share one centered `--measure`
column; rows stay 28 px high.

| Action or width                              | Behavior                                                                                                                                                       |
| -------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Click                                        | Selects a row.                                                                                                                                                 |
| Available pane content at least 1096 px wide | Selection adds an `--apparatus-width` inspector with a `--space-48` gap. Table and inspector center together; heading and footer retain the table's left edge. |
| Narrower pane                                | A click opens the field page.                                                                                                                                  |
| Enter or double-click                        | Always opens the field page.                                                                                                                                   |
| Arrow keys                                   | Move the selection.                                                                                                                                            |

The inspector shows the name, Open atom, the kind, Hide, a Reading line for
dates, the first owners with their values and problems in rubric, and the
templates that use the field.

- Template pills open their type table.
- Format reads as muted text and shows its menu chevron on row hover or focus.
- Used by opens the distinct owning blocks, including entries with no values. A
  field no block uses says Unused in `--faint`.
- The built-in `project` field includes inherited projects in Used by, owner
  counts and tables, not only explicit entries.
- ⌘-click opens any of these beside the index (Ctrl-click off Mac).
- Narrow panes scroll the table horizontally with Name held in place.

New field asks for Name and Kind together, defaults to Text, and refuses
duplicates and the characters `name::` shorthand refuses. Creating the
definition and its chosen kind is one undoable edit. The register brings
the new field into view. Redo restores the same definition.

Filtering the index does not change definitions; an empty result offers Clear
filter.

## Field pages

A field page is a specimen sheet on the outline measure, crumbed
`Fields / Name`. Rename… and Delete definition… sit at the name's right, and an
apparatus summary with mono counts (`Choice · 7 owners · 9 values`) under it. A
built-in field's Rename… is disabled. Format, Links to for relation fields,
Hide, Role and Counts as follow as rows between single hairlines, each note
inside its row. Hide offers Never, When empty and Always, with one muted line
saying what the current choice does. Role offers Standfirst, Attribute, Prose
and Citation, with a sentence explaining its presentation. Each change is one
undoable edit on the definition. The [field menu](../design.md#field-entries) in
any note opens this page, at the kind preview, Options or Links to; its Role
menu offers the same choices.

Counts as offers Nothing, Creator, Contributor and Originator, as the
[domain model](../domain-model.md#counts-as) describes. It is disabled with its
reason on a built-in field and on fields that are neither text nor relations.

A note's field entry menu is titled with the field name and names its owning
note as apparatus context. Open field definition leads, Definition… groups
Format…, Options… for choices or Links to… for relations, Hide…, Role… and
Counts as…, and Remove from this atom stays last as a danger action. Templates…
contains Add to or Remove from each owning type's template and is absent without
an owning type. This gives four root rows, or three without Templates.

Format, Hide, Role and Counts as are nested drill-ins with nine kinds, three
hide modes, four roles and four meanings. Each replaces the rows in the same
menu under a header Back. Format still opens the interpretation preview before
any change is applied; Hide, Role and Counts as retain their saving/loading
reasons and Undo notices. On a phone below 600 px with a coarse pointer, the
same menu is a pull-down with 44 px rows, and each drill-in takes a Back row.

Rename uses New field's case-insensitive duplicate rule. A built-in field's
Rename is disabled and names the reason, since the app finds it by name. An
existing name opens Merge into with affected owners, pages, templates, saved
views and conflicting values. Apply keeps conflicts as separate entries under
the surviving definition and redirects every saved recipe to that definition.
Column widths and collapsed groups are preserved. Undo restores the original
fields and exact saved recipes.

Delete definition opens an impact preview, listing affected views by name.
Archive keeps values and views readable and hides the definition from pickers.
Merge into opens the same merge preview. Detach keeps values as ordinary
`Name: value` blocks with their child notes, replacing links to the definition's
choice options with their readable labels before removing the options. Delete
values requires a separate confirmation checkbox. Every action offers one Undo,
including detaching or deleting an archived definition.

Numbered sections follow with rubric numerals and hairlines, starting at 01 and
numbering only sections shown (non-choice definitions omit Options):

| Section        | Contents and actions                                                                                                                                                                                                                                    |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Options        | Options with their uses and inline rename, then Add option; choice fields only. Option names may wrap; Uses and Edit retain their intrinsic one-line width, including on phones.                                                                        |
| In templates   | Each type's pill, the field's place in its template and the member count.                                                                                                                                                                               |
| Used by        | Up to twelve owners with their values: three columns in wide panes, two below 840 px of pane width and one below 480 px. View owner (one owner) or View all N owners opens the field-only table.                                                        |
| Problem values | The written text in rubric beside its owner and the problem. Choice rows offer Make option: create or reuse the matching option and link every matching value in one undoable change. The help reads “Make it an option, or open its owner to edit it.” |

Atoms in the pane header opens the definition in the Fields page, where names
and options remain ordinary blocks. Edit definitions opens the Fields page. The
engine refuses to delete the Fields page or to rename it beyond a change of
case, so its definitions, including the built-in task fields, stay in one
register.

Deleting an in-use choice option from Atoms opens an impact confirmation with
the affected value and owner counts. Continuing keeps its labels as written
problem values, with their child notes, rather than unresolved option IDs. One
Undo restores the options and the exact original values.

Each option in a choice field needs a distinct name. Adding or renaming
an option checks the other names in that field.

Choice and relation value pickers check the current value, expose it as selected
and start the keyboard cursor there. An unmatched choice query offers
`Add option “Y”`; adding the option and selecting it are one undoable change,
including in tables. A note's Add field picker offers `Create text field “X”`
and `Create field “X” as…`; the latter opens Text, Number, Date, Span, Checkbox,
Choice, Relation, URL and Identifier. The definition, chosen kind and entry are
created together. A new Choice field opens its value picker so its first option
can be added there.

Creating a definition always uses a new block ID. Blank outline rows under
Fields are not definitions and are never adopted or offered by field pickers.

## Kind changes

Changing kind opens an interpretation map on the field page before applying.
Register rows, the inspector and a note's field menu open the same map. It lists
every distinct written value and its use count under Mapped values, Readable as
written, or Ambiguous or unreadable.

The directory, field definition and template use one shared format menu with
descriptions and the note `Changing format leaves value text unchanged.`
Disabled built-in formats explain `Built-in task fields keep their format`.

Choice rows have an editable option name and a mapping checkbox. Existing
options are reused; different written values can share one name. Unchecking a
row leaves it as written. Relation rows propose a page only when its title or
alias matches exactly and uniquely. Choose atom adjusts the target. Create atom
explicitly requests creation during Apply and files the page under the field's
only Links to type, or makes it a source when that is Source. Blocks are chosen
by hand after the change. Other kinds show their readings, including inclusive
year bounds for Span.

Apply changes the kind and all reviewed mappings in one undoable edit. Unmapped
values stay as written and show a problem when unreadable. Owners and child
atoms stay in place. Cancel writes nothing.

## Links to

Relation definitions show **Links to** below Kind, both on their page and in the
Fields inspector. The checklist offers Source first, then the types, and applies
as one undoable change; no selection reads **Any atom**. Members of the selected
types qualify whether they are pages or tagged blocks inside a page, and Source
admits any source. A reference outside the selected types stays written and
reads as a problem.

Links to, Hide, Shows as and Counts as keep focus on their button when their
popup closes after a change, and selecting another field in the inspector closes
any of them still open.

Library Author, Editor and Translator start with Person and Group targets.
Import and the one-time workshop backfill file untyped creator pages as Person
without changing pages already filed elsewhere.

Metadata suggestions, field-slot pickers and value pickers for such a field show
members of the target types. Page titles and aliases match with the workshop's
name folding; an exact alias match does not offer duplicate creation. Blocks
match by label and show their page beside it. Blocks on the owner's page lead
under **On this atom**, and the owner is never offered. A query that names no
page exactly offers **Create person “Name”** and **Create group “Name”**,
creating and filing the page together. A field that links to Source offers
**Create source “Title”**, a manual record in the Inbox. A type with block
members offers no creation.

Enter commits the relation query as it is written at that moment, including
before its candidates arrive. A pending query never permits accepting an older
query's highlighted target. The accepted query and target constraints enter the
value's durable outbox immediately; reloading during lookup resumes the
selection and stores its canonical reference without reopening the picker.

Without Links to types, the picker offers pages, and from the third character
also blocks found by search under **Atoms**.

## Type page template

A type page shows its template under the title as a Template section, closed by
default, headed like the [journal's sections](journal.md#section-heads): the
name, a hairline, the template's fields in order in the apparatus, and a
chevron.

Open, it shows the same field rows as the type's Fields tab, described below.
Add field opens the field picker without the fields already there. A new name
offers Create text field and Create field as…, which add the definition and its
template place in one change.

### Field rows

The type page and the Fields tab list a template with one row design: Name,
Format and right-aligned Uses in template order. Uses counts distinct owning
atoms across the workshop, including empty entries, with a tooltip explaining
its notebook-wide scope. Built-in task field names stay lowercase. A name opens
its field page. Format has a faint menu chevron and reads as Relation → Person,
Group for a relation, any atom when it has no Links to types, and as Choice · 3
options for a choice field. Format opens the shared menu of nine kinds with
descriptions, then Links to… for a relation, Options… for a choice and Open
field definition.

- A kind every value already reads as applies in place, as a field with no
  values always does. Otherwise the field page opens its kind review for that
  kind.
- Links to… opens the same Links to chooser as the field page.
- Rename, Move up, Move down and Remove appear on hover or focus and remain
  visible on coarse pointers. Rename edits the name in the row; Enter or leaving
  the input saves it and Escape cancels. A built-in field's Rename is disabled,
  and a name another field holds is refused, since merging belongs on the field
  page.
- A required field reads `required` after its name, and its Remove is disabled
  with the reason, such as Books require author. The field menu's Templates… and
  the table's column menu disable their Remove from template the same way.
- Each rename, kind change and Links to change reports itself beside Add field,
  such as rank links to Person, with an Undo while it is the latest change.
- Task's built-in fields have a quiet apparatus `built-in` mark here only.
  `status` also reads `required`; it alone cannot be removed from the Task
  template. Built-in task names, formats and global deletion are protected.
  `repeat` has Repeat format, while `scheduled` and `deadline` have Date + time
  format.

Under the list, a gap line appears only when at least one missing field has Hide
set to Never. It reads `19 empty fields on 7 people`, using the tag's plural
noun, with Fill missing fields. This gives each affected atom an empty entry for
every template field it lacks, placed in template order, in one workshop
command. Undo beside the result removes the entries it added that are still
empty; an entry that gained a value or a note stays. Changing the template never
rewrites atoms.

## Type fields tab

The type's Fields tab opens its field template as a third in-pane view, with the
same List, Table, Fields and Cards strip. All four tabs, the table title and the
pane title read the kind as the sidebar does: its glyph and plural, or the
spelling you wrote for a tag that only marks blocks (`#essay` titles `essay`,
not `essays`), and List, Fields and Cards share one left edge. Fields counts the
template's fields and Cards its card templates, not values or cards on members,
and an empty template shows no count. Its bounded register lists the template in
the [field rows](#field-rows) the type page uses. Usage counts are workshop-wide
distinct owners, including empty entries.

Add field and Fill missing fields keep the type page's editing behavior. List,
Table, Fields and Cards share the eyebrow, which shows only the tag's register
name, such as People, linking to its index. On a phone the crumb steps aside.
The field count appears in the Fields tab, not again beside the title. Where
there is no type-page menu, Icon and name… is a quiet control at the end of the
editing toolbar. The global Fields register remains separate.

While Fields is open, the Table tab shows the register's member count, including
active task, question, source and project atoms without written type
memberships.

## Field bed

An owner's populated fields stay visible at rest. Standfirst sentences lead,
without labels. Attributes and citation fields share a compact label and value
column; citation references show siglum · locator. Prose fields follow at full
width. A page's empty template slots stay visible under its heading. A nested
owner's empty template and recipe slots stay quiet until it or one of its fields
is focused. On phones, labels stack above values and long text wraps within the
measure.

Tasks are the exception at rest: only their checkbox and compact facts show.
Focusing the atom reveals a single bed for task-backed and user fields, in Task
template order. Filled fields remain after removing their slot. `status`,
`scheduled`, `deadline`, `priority` and `repeat` write the task record, and
`project` writes its existing relation entry, with an ancestor fallback marked
inherited. An appointment shows `scheduled` plus fields the person adds and Make
task. On the touch cover the same bed is one sheet with inline date editing,
never a second stacked popup.

A value click, or Enter on a selected field, begins filling that owner. Relation
pills instead open their target; a pencil on hover or focus, always visible on
touch, or F2 edits them. Multiple values share one row, and every empty field
keeps the two-column label and `Add…` presentation. Date and number values use
mono.

Tab and Shift-Tab move through fields and missing slots in template or recipe
order. Reaching a missing slot creates its entry and value. Shift-Enter adds a
newline. Enter on an empty value leaves for the owner's next ordinary row. While
its value picker has a query or an arrow-key highlight, Enter picks instead.
Escape leaves without moving. Outside filling mode, Tab and Shift-Tab retain
outline indent and outdent. Each value keeps its ordinary undo history.

Every field commit returns keyboard ownership to its value editor, its selected
value row or the next slot, never the page body. Accepting a Choice or Relation
keeps filling mode active, so Tab still advances without changing the value's
parent. Tab commits a valid Date draft before moving; an invalid draft stays
open with its error. At either end of the owner's slots, Tab keeps the current
row selected. Undo and Redo restore a controlled value's row without reopening
its picker.

Creating a text field opens its first value editor and keeps immediate typing
and Backspace corrections through the pending handoff. Its accepted text enters
the local outbox behind creation, so Escape ends editing without discarding it
and reloading before the response still restores the value. Saving or canceling
a definition or option rename returns focus to the field page, so its history
shortcuts remain available.

Commands → Add field targets the selected block, or the page when no block is
selected, and names that context in the palette. Atom menu → Add field always
targets the page, even while a block or field value is selected.

In Read, filling a field value that its holder-scoped register does not display
switches to Outline and edits that same value; it never transfers typing to
another row.

For a perspective, Add field begins with From this recipe: missing Gist, Work,
then the subject's explicit or derived criteria. The recipe suggests, never
requires.

## Tables and views

A table is a query shown as rows. New view… in the sidebar or Commands asks for
Notes, Questions, Perspectives, Sources, Tasks or Highlights first. The first
toolbar chip names the source and changes it. Existing type tables and note
views keep their scope.

### Register and header

The heading, mode strip, toolbar, query chips and footer stay centered on the
page's `--measure`. The grid uses the available pane width and scrolls
horizontally on its own, with the title held at the left. More columns never
widen or shift the heading and controls.

The type and Register sit in quiet apparatus above a Piazzolla view name. Its
menu lists all members of the source or type and its saved views, then Save as
view…, Rename and Delete separately. A checkmark means the current query and
recipe equal that row's saved query. Opening a view alone does not earn a
checkmark. When they differ, the open row shows faint apparatus Modified. Save
changes updates a saved view in one undoable edit, and Revert changes restores
its saved query and recipe. The footer offers Undo after saving; ⌘Z and ⌘⇧Z also
undo and redo the update. The one-line purpose under the name edits in place.

A kind's Table mode, reached from its List tab, keeps List's head so switching
modes moves nothing: the same type crumb above the title, no Register label, the
same glyph, title, tally and create action in the same places, and the tally,
footer and empty state in List's nouns (`9 atoms`, `16 tasks`,
`No people yet.`). Its purpose waits in the view menu as Add purpose… until it
has text. The pane title, its glyph and the sidebar's selected row name the
kind, as in List.

A saved view with a detached or deleted field names the remembered field and
offers Remove from view. Results pause instead of showing an empty result or a
raw identifier. Removing the field clears its filters, sorts, columns, grouping
and phone card references, and saves the repaired view. Undoing the field change
restores the original recipe.

A type with a required field that some rows lack adds `· 3 need author` after
the member count, counted within the table's own query. It adds that field's
`is empty` filter to the filters already set. An empty required cell reads faint
apparatus `needed`.

A type shares `List N`, `Table N`, `Fields N` and `Cards N` tabs with its
[finding aid](notes.md#finding-aid) and template registers. List and Table count
the query retained when switching modes, not the unfiltered type total; List
counts notes only, while a kind's Table lists its tagged blocks after its notes,
so both routes to a type's Table show the same rows. Fields switches the same
pane to that type's ordered template. List, Table, Fields and Cards share the
type crumb, which opens the ordinary type page. On a phone the crumb steps
aside.

### Delete view

Delete view confirms that rows are not deleted unless Ask before deleting views
is off in [Settings](settings.md#preferences). Library, task and table views all
offer Undo for ten seconds after deletion; restoring a view keeps its name and
query.

After deleting a table view, its confirmation closes and the table keeps the
query with View deleted and Undo. The pane stops reading the deleted view until
it is restored.

### Embedded views

A saved view's menu offers Embed on atom…. Its page picker inserts an ordinary
reference block and opens it on that page. `/Embed view` and Commands offer the
same saved views while writing. An embedded table fades columns past its right
edge and counts them with `+N ›`, as a table does, and leaves empty cells blank;
the `Add…` prompt shows only on the focused cell.

An embed follows the saved query, columns, sorts, groups and layout, with twelve
visible rows and Show all N to open the full view. Editing an ordinary field
uses its canonical value block and one undo; derived attributes remain
read-only. Committed workshop changes update the result. Phone cards use the
saved card fields.

Enter returns focus to the committed cell before its save finishes. ⌘Z then
undoes that commit, even when it created the field's first entry and value.

### Toolbar

The source chip, Search rows, Filters, Sort, Group and Columns align to the
register. Applied filter and numbered sort chips sit beneath the controls and
remove with their own ×. Chips wrap on narrow panes. A new sort follows the
existing keys rather than replacing the primary key. Its left arrow raises its
priority.

Sort, Group and Filters list the type template's fields first, then built-in
attributes, then the workshop's other fields. Sort and Group head each run with
its section and check the fields in use; choosing a sorted field again flips its
direction. Filters names each field's kind at the row's end.

Filter and sort chips wait for field definitions before naming their fields, so
loading does not briefly label a saved field as missing.

Filter chips show resolved target titles rather than stored references or IDs.

Filters offer conditions by kind. Choice and Relation offer **is**, **is not**,
**has a value** and **is empty**. Choice selects an existing option, while
Relation selects a member of the field's target types. Text, URL and Identifier
also offer **contains** and **has the field**. Number and Date add **>**, **≥**,
**<** and **≤**. Checkbox offers **is checked** and **is not checked**.

**Has the field** means an entry exists, even blank. The condition **has a
value** means at least one authored value is nonblank, including problem
readings. The condition **is empty** means none is nonblank. Presence is offered
separately on scalar kinds, not on Choice, Relation or Checkbox. Relation
filters store target IDs and their chips follow current labels. A legacy
unresolved value is marked in the picker and needs a target selection.

Each picker lists the source's attributes before its fields. Holder, Subject,
Parent question, Program, Creator and other relation attributes use the same
picker as relation fields. Choice attributes offer their written options. Date
conditions offer Today, 30 days ago, A week from now or a written date. Before
and After also offer Or empty. Relative dates stay relative in saved views.

Choice sorts follow the options' order on the field page, first option first
when ascending. Problem values follow all options and empty values come last in
either direction. Relation fields sort by their target labels, not authored
reference labels. Title sorts use the finding aid's case- and diacritic-folded
filing key, placing accented Latin titles with their base letters. Sorting
by Title from the column heading changes the same sort as the Sort menu.

Span sorts compare start year, then end year. Open starts sort first and open
ends last among equal starts. Unreadable and empty values follow readable spans.
Span filters offer overlaps, before and after; overlap includes both boundary
years. Cells keep the authored notation.

Group offers attributes and fields, except Title, which would make every row its
own group. A heading shows its label and distinct row count; clicking it
collapses or reopens its rows. Collapsed heading keys travel with the saved
recipe.

### Perspective layouts

Layout offers Table, Register and Matrix beside Group. Register and Matrix
require Perspectives; other sources show the reason beside their unavailable
choices. A kind's Table mode leaves Layout out, since its Table tab already
names the layout. Old views remain Table.

Register starts grouped by Subject, with Holder also available in Group. Each
perspective slip leads with its siglum and holder, then its standfirst sentence,
an aligned attribute and citation bed, full-width prose and labeled argument
relations. Open perspective zooms into the perspective; the subject link opens
its original page or question.

Click a value or focus it and press Enter to edit. Values use the field bed's
kind pickers and the outline's text editor. Tab and Shift-Tab commit the current
value and fill the next or previous field in recipe order. Shift-Enter adds a
newline; Enter on an empty value and Escape leave the editor. Each committed
value has one undo in its original page history.

Live result refreshes keep the row's editor and focus. Clicking an empty value
writes its entry and text together at commit, so one undo removes both. Tab
filling creates a missing recipe slot when reached.

Matrix shows one sheet per subject, with holders as rows and criteria as
columns. This keeps six perspectives and three criteria readable without six
narrow prose columns. Cells use the existing Compare matrix editor, references
and undo. A subject without criteria explains how to add them in Compare; an
empty result offers the table's Clear filters action.

On phones the register's labels stack above values. Matrix rows become holder
slips with a labeled cell for each criterion. Every value stays within the pane
instead of scrolling the document sideways. Saving and reopening keep the layout
with the other recipe choices.

### Grid

Apparatus headers are sticky on `--canvas`, with the title sticky at the left.
Cells are 13 px; rows are at least 28 px, divided by horizontal rules and one
edge beside the title. The title cell is Piazzolla, the same voice as a page
title. Gloss and other authored cells stay in Plex.

| Value              | Appearance                                                                                         |
| ------------------ | -------------------------------------------------------------------------------------------------- |
| Titles             | Piazzolla at the cell size. The faint `in <page>` line under a block title stays in the apparatus. |
| Numbers and counts | Right-aligned tabular mono.                                                                        |
| Dates              | Left-aligned mono.                                                                                 |
| Choices            | Quiet pills.                                                                                       |
| Relations          | Gilt pills.                                                                                        |

Source values keep the first authored label and hostname, with a named derived
Refs column opening every original URL destination. Labels can be Markdown links
or `Title: URL`; bare URLs use their hostname/path. Remaining prose stays
visible, and invalid readings retain their warning.

Note and tagged non-page members share the same grid and field cells, ordered
notes first and then blocks while retaining query order within each kind. Only a
mixed register inserts a full-width apparatus Tagged atoms row with its mono
count and a hairline above; a block-only register needs no divider. Block titles
use the same three-line clamp and More/Less expansion as note titles, followed
by a faint apparatus `in <page title>` line (the journal date for journal
pages). A run of blocks from one page names it on the first row only. A group
heading or the Tagged atoms row starts a new run. Titles reuse the outline's
quiet card display: direction arrows are faint and cloze answers have a dotted
underline.

Columns past the right edge fade under the rows. `+N ›` at the header's end
counts them and scrolls to them; the badge sits on a solid ground, so no header
label shows through it. A checkbox cell draws the same box as the field bed, an
empty one included, and an unreadable value shows in the warning color with its
reason on hover. The grid is as wide as its columns (a 340 px title and each
column's own width), not stretched to the pane.

### Editing

Enter or double-click edits a single plain text, number, URL or identifier value
inline. A cell with one value or none of kind choice, relation or date opens
that kind's [value editor](../design.md#field-entries) on the cell, and a
checkbox cell toggles on click or Space, keeping focus. Editing a missing field
creates its entry on that owner, including a position, question or highlight
block. Choosing an option writes a reference to that option, as in
`Field:: [[option]]`. This works for non-template columns too. Pills follow the
outline: a choice pill opens its options and a relation pill opens its target.
⌘-click opens either beside (Ctrl-click off Mac). Cells with more than one value
open the field's source outline beside the table. Task attribute cells use the
same task editors as the bed; other attribute cells are read-only.

Tasks offer user fields in Columns, Filters and Sort beside `status`,
`scheduled`, `deadline`, `priority`, `repeat` and `project`. The built-in
`project` field resolves explicit and inherited membership. Editing a user field
changes the same entry shown under the atom. The legacy `@due` column still
reads and edits `deadline`; saved recipes need no migration.

Inline text editors keep authored line breaks. Shift-Enter adds a newline; Enter
commits the value and returns focus to its cell before saving finishes. An
immediate undo follows that save. Tab and Shift-Tab commit the value and land on
the neighboring cell in reading order, staying put at the first and last cells.
Leaving with a click commits without taking focus back from the new target. Rows
that re-sort after an edit glide to their new places, and a long list just
updates.

Cell focus follows the member and field, whether a note or a tagged block, so an
edit that re-sorts the table keeps the keyboard on that member's value.

Changing the column selection returns the grid to its left edge. Entering an
inline editor preserves that scroll position; keyboard focus reveals its cell
beside the sticky title and below the sticky header. Committing keeps the
focused cell visible, including at the bottom of the grid.

⌘Z and ⌘⇧Z in the table undo and redo its value edits. Repeated Undo and Redo
are applied in the order pressed, including while a previous save or history
step is pending. Clearing a value preserves its block and child notes; refilling
reuses a blank value block. Inline editors do not replace structured text with a
rendered label.

### Managing rows

Type tables offer New type… (using the type's name) in their header. An untyped
Questions register offers New question…. Both open the shared creation slip with
its kind locked. It creates and files a typed page or question in one change, or
files an existing page. Creating a page joins the table's undo history as one
step: ⌘Z removes the page, its children and its memberships; redo restores the
same page and child IDs.

Creation stays in the table, reveals the row and focuses the first empty
editable field after Title, opening its inline editor or kind picker. Checkboxes
receive focus without toggling. Read-only attributes are skipped. Phone cards
and rows without an empty editable field keep title focus. Shift+Enter opens
beside with the new page's body caret; on coarse layouts with two visible panes
this is the default. A new page excluded by the current query gets an Open atom
notice instead of changing the filters.

Each row's titled actions menu offers Open, Open beside, Rename… and Delete…
last. It names the row and is a pull-down on coarse phones, with the row's name
left to the row itself. Rename edits the title in its cell; F2 on a focused
title does the same. Enter or leaving the input saves, Escape cancels, and the
change joins the table's undo history. Ordinary title click and Enter still open
the row. Delete confirms the page and all its blocks, or the tagged block and
its children, and offers Undo using the page-deletion toast or the table's block
history.

### Columns

Columns start with the type template's fields, then fields present on all
members of the type or the view's base membership, including blank entries.
Search rows, filter predicates and pagination never remove or reorder these
columns. Field-only views use owners of any named filter field as their base
membership. Fields used by filters remain available even when every value is
empty.

New entity views start with the source's key attributes, its standfirst fields,
then fields filled on at least a quarter of the first result's rows. There are
at most six starting columns, including Title and derived Refs. Perspectives
start with Holder and Subject. Questions start with State, Perspectives, Last
assessed and Revisit. Sources start with Creator, and Highlights with Source.
Saved recipes keep their chosen columns.

Columns hides or restores attributes, fields and derived Refs. Title only starts
a compact selection. Find columns narrows the choices without changing the
recipe. Column headers drag into order; their menus also offer Move left and
Move right. A header's hover band and click target fill its column to within 4
px of each rule. Dragging a header's edge resizes it. The sticky title stays
first and is weighted more heavily than ordinary fields: 170 to 340 px wide, 340
by default. Chosen columns and widths belong to the query recipe and never
change the type template. Search and filtering retain them. Older views without
a recipe start with their existing pane-local visibility.

With text in Find columns, Only these selects the matching columns together,
keeping widths and order for columns already selected.

Derived Refs sit beside their visible backing field. Hiding the field also hides
its Refs. The separate Refs toggle stays pane-local and is never a saved column
key.

Column menus contain sort, filter and hide. Edit field opens the field page and
its reviewed kind-change map. Remove from template is separate. Add field to tag
template and Open tag template remain explicit actions.

### Footer

The footer has a persistent `N of M members` (`1 of 1 member`) readout, or
`N of M atoms` in a kind's Table mode, on a hairline like the Fields register's
count, followed by `· Show 500 more` while more results remain. Appending
retains the loaded rows, scroll position, sort and filters; the action
disappears when every result is loaded.

Queries page by a zero-based offset with block ID as the deterministic ordering
tie-breaker. Totals cover all matches rather than one batch; column metadata
covers the base membership before search and filters. Tagged block members count
toward both totals rather than disappearing from membership. Load errors stay in
the footer.

### Empty states

An empty result names the source and the conditions that excluded its rows.
Clear filters removes search, field and link conditions without dropping the
chosen columns, sorts or grouping. A source with no rows and no conditions says
that it has none yet.

### Opening and selection

| Input or layout                           | Behavior                                                                                                                                                                                                                                                                            |
| ----------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Desktop title click or Enter              | Opens the entity in its original place. Tables fill the pane to the right when one exists; otherwise they use their own pane. A perspective opens its dossier, a question its block and a highlight its passage. ⌘-click or ⌘Enter opens beside (Ctrl-click or Ctrl+Enter off Mac). |
| Selected row                              | Gilt left bar and an explicit open-beside affordance.                                                                                                                                                                                                                               |
| Coarse pointer at least 900 px wide       | A row tap opens the canonical note or block beside by default.                                                                                                                                                                                                                      |
| Coarse pointer below 600 px of pane width | Becomes cards with a table options sheet.                                                                                                                                                                                                                                           |

### Cards and options sheet

On coarse pointers below 600 px of available pane width, cards replace the grid
without lateral scrolling. The head is List's: the count above a large Piazzolla
title with no glyph (`9 people`, the figure in mono, ending `· modified` when a
saved recipe has changed), then the List, Table, Fields and Cards strip without
counts on List and Table, then the find well. An empty purpose stays hidden and
a set purpose reads under the title. The head scrolls away with the cards under
the nav bar, whose end holds the New action (New type…, using the type's name).
The repeated register eyebrow and in-page New action are hidden. The type crumb
steps aside.

The well holds the glyph and Find in the type's plural, with a filter control
inside its end. The control opens the Table options sheet: Views and From, then
Filters, Sort and Group (and Layout where offered), then Columns and Card
fields. Each opens in place in the sheet, over its rows. Views holds the view
actions, including Save as view and Add purpose…. Save changes and Revert
changes appear at the sheet's foot when a saved view differs. A narrow pane in a
wider touch window retains the fixed Find and Query bar above bottom navigation.
Its count includes active text, link conditions, filters, sorts, grouping and a
non-default source.

Each row is a card: its Piazzolla title with a small chevron at the end, then a
label-left, value-right property row for each visible column the row has, in
column order. Dates read in prose (`Oct 23`), never ISO, and empty fields are
left out. A row with references ends in a foot line (`1 reference`, the figure
in mono) that opens them. The whole card opens the note; a property row still
opens its field's entry. A long press lifts the card and opens its Open, Rename…
and Delete… menu, since a phone has no hover ··· and no Open beside.

Notes and tagged blocks share the same ordered list, with the counted apparatus
divider only for mixed membership. A block's card names `in <page title>` under
its title, once per run of blocks from one page. Gloss values clamp to two
lines. The grouped field hides inside its own groups, whose counted hairline
headings stick while scrolling.

Task cards lead with the status glyph and show compact planning facts, including
deadline warnings and late dates, above their other property rows. Finished task
titles recede with a strike-through.

Columns chooses Card fields. When a view has chosen them, only those show, and
every sort field is always included except the field already named by its group
heading. Filters has 44 px targets and an explicit Apply. Draft selections leave
the rows and totals unchanged; saving the named view remains separate. Saving
and reopening restore columns, widths, sort priority, grouping, collapsed
headings, card fields and purpose, including after a reload. Pagination, load
errors and Undo remain available at the end of the cards. At least 600 px of
pane width and fine pointers retain the existing header, toolbar and grid.
