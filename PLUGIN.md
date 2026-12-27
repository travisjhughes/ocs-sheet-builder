# Title Block Builder (`opencad.title_block_builder`)

## Commands

| Command | Description |
|---------|-------------|
| `TITLEBLOCK` | Builds or changes a title block, in a wizard |
| `TITLEBLOCKPLACE` | Puts a title block on a sheet and fills it in |
| `TITLEBLOCKMANAGE` | Values, revisions and scales of all sheets |
| `TITLEBLOCK_DO` | Internal: writes what a window asked for. It does nothing when typed |

## What is in a drawing

- A title block is a block with attributes on layer `TITLEBLOCK`. Its base point is the lower left corner of the paper, and its units are millimetres or inches.
- Values that are the same on every sheet are custom properties of the drawing. The attributes show them with fields. The name of the sheet, the name of the file and the dates are fields too.
- The scale is plain text. The plugin writes it when a viewport of the sheet changes.

## XDATA

Application `OCS_TITLEBLOCK`, on objects in the block:

| Object | Records |
|---|---|
| The border (a closed polyline) | String `DESIGN`, then strings of at most 250 bytes. Together they are the design as JSON, at most 16,000 characters. |
| Each object of the logo | String `LOGO`, so that the logo comes back when the block is made again. |

The JSON has a `version`. The plugin refuses a newer one than it knows and changes nothing. It checks a design before it uses it, because a library file can come from anywhere.

## Files

- The folder of the library is in `ocs-title-block-builder/settings.json` in the settings folder of the user.
- A library file is written under a temporary name and then renamed, so a write that fails leaves the old file.
- The plugin uses no network.
