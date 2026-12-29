# Sheet Builder

A plugin for [Open CAD Studio](https://github.com/HakanSeven12/OpenCADStudio). It sets up sheets: it builds title blocks with a border, puts them on sheets with one or more viewports that fit, fills them in, and keeps all sheets of a drawing right.

![The cells of a title block](docs/images/cells.png)

![A plotted sheet](docs/images/sheet.png)

## Install

1. Open the **Plugin Manager** in Open CAD Studio.
2. Enter `travisjhughes/ocs-sheet-builder` and install it.
3. Restart the program if it asks for it.

The plugin has a ribbon tab of its own, **Sheet Builder**. It needs a version of Open CAD Studio with plugin API 114, on Windows (x86-64), macOS (Apple silicon) or Linux (x86-64). The web version of the program has no plugins.

## Commands

| Command | What it does |
|---|---|
| `TITLEBLOCK` | Builds a title block step by step, or changes one. |
| `TITLEBLOCKPLACE` | Sets up a new or existing sheet: its title block, its viewports and its values. Opens by itself for a new layout. |
| `TITLEBLOCKMANAGE` | Edits the values of all sheets, adds revisions, checks the scales. |

## Build a title block

Run `TITLEBLOCK`. The drawing does not change before **Finish**.

1. **Sheet**: start from a new title block, from one of the drawing or from one of the library. Choose the paper and the margins.
2. **Style**: a strip along the bottom, a strip along the right side, or a block in the lower right corner.
3. **Cells**: choose a cell from the list, and what it has. The picture marks the cell.
4. **Logo**: an SVG, PNG or JPEG file of at most 20 MB. You can go on without one.
5. **Finish**: enter a name, and choose where to keep the title block.

A cell can have a value, a fixed text, the logo, a table of revisions, or nothing. A value is one of these:

| Value | Meaning |
|---|---|
| **Same on every sheet** | You type it once for the drawing, such as the project. |
| **Different on each sheet** | You type it for each sheet, such as the title. |
| **Filled in** | The name of the sheet or of the file, the date of the plot or of the last save, or the scale of the sheet. |

Click a cell in the picture to choose it. Drag it onto another cell to change the places of the two. **Change places with** and the **Move** buttons do the same without a mouse.

The logo is kept in the drawing. An SVG file becomes lines and filled areas, which plot sharp at any size. One with effects that lines cannot show, such as gradients, becomes a picture. Links in an SVG to other files are not followed: a linked picture is left out, and the wizard tells you. What a PNG or JPEG file holds besides the picture, such as where a photo was taken, does not go into the drawing.

## Set up a sheet

Make a new layout, and the window **Set up a sheet** opens for it. **Skip** leaves the layout as it is. `TITLEBLOCKPLACE` opens the same window at any time, for a new sheet or for one that is there.

1. **Title block**: one of the drawing, one of the library, or **None** for a sheet with viewports only. The sheet gets the paper of the title block.
2. **Viewports**: none, one, two side by side, two stacked, four, or one large and two small. The picture shows them with their numbers.
3. **View template** and **Scale**: one for each viewport. **Automatic** is the largest scale of the list that shows the whole model. A template with a scale of its own sets the scale. The list of templates is there when the drawing has some.
4. **Same on every sheet** and **On this sheet**: the values of the title block.

Each viewport starts on the middle of the model. Pan it to its part, then lock it. When you zoom in it, its scale changes, and the title block follows. A single viewport with the scale **Automatic** shows everything and is locked already.

The viewports can be chosen on a sheet that has none, or only the first one that the program made. Those that you made or changed stay.

### When the window opens by itself

It opens for a new layout that is on the screen and holds only the first viewport of the program. It stays closed for a copy of a sheet, a layout from a template file, and the sheets of Plan Sheets and Section Sheets. It also stays closed when `LAYOUTCREATEVIEWPORT` is 0.

To turn it off, clear **Open this window for each new layout** in the window. This is kept for all drawings.

A script or another program that makes a layout with `-LAYOUT New` finds the window open too. Turn the switch off before you run one.

### On a sheet that is there

One viewport that reaches out of the free space is made to fit. It keeps a scale that you chose. Clear **Make the viewport fit in the free space** to leave it as it is. Several viewports, those with a shape of their own and those of Plan Sheets always stay.

OCS gives a new layout a page in millimetres, also in a drawing in inches. While nothing else is on it, the title block brings its page and the units of the drawing. Any other layout keeps its units, and the title block shows the scale that is true on the paper.

On a sheet that has a title block, the new one takes its place. Values with the same short name stay. When other values would go, the window lists them and asks first.

## Title blocks for Plan Sheets

`PLANSHEETS` of Open CAD Studio lays a large plan over several sheets. Its window has a list **Title block** with the title blocks of this plugin that fit the paper: those of the drawing and those of the library. Pick one, and the window sets the margins so that the views stay in its free space. **Create** makes the sheets with the title block on them, and one UNDO takes back both.

When you change the set, new sheets get the title block too. Another title block takes the place of the old one, and values with the same short name stay. A title block that you moved, turned or scaled on a sheet stays as it is, and the command line names the sheet.

## Change it later

**Change the design of** in `TITLEBLOCKMANAGE` opens the wizard again. All sheets with the title block follow in one step and keep their values. The paper of a title block that is in use stays: for another paper, start from a copy.

The scale in a title block follows the viewport of its sheet, in the same undo step. A scale that somebody typed stays, and `TITLEBLOCKMANAGE` tells of it. A sheet with several scales shows `As noted`, and one without a viewport `NTS`.

## The library

The library is a folder with one DWG file for each title block. Choose the folder on the last page of the wizard. The plugin remembers it. The files are normal drawings, so `INSERT` reads them too.

## Good to know

- One UNDO takes back what a window did in the drawing. A file in the library stays.
- The title blocks are normal blocks with attributes, on layer `TITLEBLOCK`. They stay right in a program without the plugin. Only the scale does not follow there.
- The plugin uses commands of the program. When `SCRIPTCOMMANDS` is 0 it cannot work, and it says so before it changes anything.
- A text that is too long gets narrower, down to 70 %. The command line names those that still do not fit.
- A shared value without a text shows `----` until you fill it in.
- The plugin has the 24 languages of the program. The translations are made by a machine, and corrections are welcome.

## Build it yourself

```sh
cargo build --release
cargo test --lib
```

The tests in `plugin/tests/host.rs` run the plugin in the real program, without a window. `OCS_BIN` names the program:

```sh
OCS_BIN=/path/to/OpenCADStudio cargo test --test host
```

Two of them, and the measurement of a large drawing, type into a table, which the test channel of the program does not know yet. They need the program built with `plugin/tests/host-table-cells.patch`.

[PLUGIN.md](PLUGIN.md) describes what the plugin keeps in a drawing.

## License

GPL-3.0-only, as Open CAD Studio.
