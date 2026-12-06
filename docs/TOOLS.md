# Tools

Lightroom MCP gives your assistant 54 tools. You do not call them yourself; you ask in plain language and the assistant picks. This page lists what is available.

## Find and look

| Tool | What it does |
| --- | --- |
| `search_photos` | Find photos in Lightroom that match your search filters. |
| `get_selected_photos` | Lists the photos you have selected in Lightroom. Empty if none are selected. |
| `resolve_photo` | Find one exact photo by its file name, path or ID. |
| `get_photo_metadata` | Read a photo's camera data, location, keywords and develop settings. |
| `get_develop_settings` | Read the current Develop slider settings for one or more photos. |
| `get_photo_preview` | Get a JPEG preview of a photo without changing the selection. |
| `create_contact_sheet` | Make one grid image of several photos so you can compare them. |

## Edit

| Tool | What it does |
| --- | --- |
| `set_develop_settings` | Change Develop sliders on one photo or many, then check each result. |
| `copy_develop_settings` | Copy develop settings from one photo to others, all or chosen ones. |
| `capture_edit_baseline` | Save a photo's starting look so later edits can be compared with it. |
| `compare_photo_edit` | Show the starting, last accepted and current versions side by side. |
| `accept_edit_comparison` | Mark the reviewed version as the reference for the next edit. |
| `create_snapshot` | Save a named snapshot of a photo's current edit in Lightroom. |

## Presets

| Tool | What it does |
| --- | --- |
| `list_develop_presets` | List Lightroom presets and the checkpoints saved by this tool. |
| `get_develop_preset` | Show what a preset changes, without applying it. |
| `compare_develop_presets` | Show the differences between two presets. |
| `apply_develop_preset` | Apply a chosen preset to photos, with optional snapshots first. |
| `create_develop_preset` | Save chosen develop settings as a new named preset. Never overwrites. |
| `export_develop_preset` | Copy a preset file to an allowed folder without overwriting. |

## Masks and local adjustments

| Tool | What it does |
| --- | --- |
| `list_masks` | List the masks on one photo. |
| `create_mask` | Add an AI subject, sky or background mask, or a radial or linear mask. |
| `get_mask_settings` | Read the local adjustments and shape of one mask. |
| `set_mask_settings` | Change the local adjustments of one mask. |
| `set_mask_geometry` | Move, resize, rotate or feather one radial or linear mask. |
| `invert_mask` | Flip one mask so it covers the opposite area. |
| `delete_mask` | Remove one exact mask from a photo. |

## Cleanup spots

| Tool | What it does |
| --- | --- |
| `list_cleanup_spots` | List the spot removal, heal and clone marks on a photo. |
| `get_cleanup_spot` | Show one cleanup spot and its settings. |
| `edit_cleanup_spot` | Move a cleanup spot, or switch it between heal and clone. |
| `delete_cleanup_spot` | Remove one cleanup spot. The photo itself is untouched. |
| `open_cleanup_tool` | Opens a repair tool in Lightroom. You draw the fix yourself. |

## Rate, label and describe

| Tool | What it does |
| --- | --- |
| `set_rating` | Give a photo 1 to 5 stars, or 0 to clear its stars. |
| `set_flag` | Mark photos as picked, rejected or unflagged. |
| `set_color_label` | Set or clear a red, yellow, green, blue or purple label. |
| `apply_photo_decisions` | Plan ratings and flags for many photos, then apply them after review. |
| `set_metadata` | Edit caption, credit, contact, rights and workflow text. Blank clears a field. |
| `set_location` | Edit location text such as city, state and country. Blank clears a field. |
| `set_gps` | Set a photo's GPS coordinates, keeping its altitude unless you change it. |

## Keywords and collections

| Tool | What it does |
| --- | --- |
| `list_keywords` | List keywords and their paths, filtered by parent or search text. |
| `set_keywords` | Add or remove keywords on chosen photos. Missing keywords are created. |
| `rename_keyword` | Rename one keyword, unless the new name clashes with a sibling. |
| `list_collections` | List collections and collection sets with their full paths. |
| `get_collection_photos` | List the photos in a collection, a page at a time. |
| `create_collection` | Make a new collection, creating any missing sets above it. |
| `add_to_collection` | Add chosen photos to a regular collection. |
| `remove_from_collection` | Take photos out of a regular collection. The files stay put. |
| `delete_collection` | Delete a collection or an empty set. Its photos are kept. |

## Import and export

| Tool | What it does |
| --- | --- |
| `import_photos` | Bring in a file or folder, including subfolders by default. |
| `export_photos` | Start an export job that saves photos and reports each file's result. |
| `export_photo_metadata` | Save a photo's metadata to a JSON file. Will not overwrite by default. |

## Jobs and status

| Tool | What it does |
| --- | --- |
| `lightroom_status` | Shows the open catalog and which features are available. |
| `list_jobs` | List recent export jobs and reviewed change plans. |
| `get_job` | Check the progress or result of one job. |
| `cancel_job` | Stop a running export. Files already exported are kept. |

## Good to know

- Edits are ordinary, non-destructive Lightroom edits. You can change or undo them in Lightroom.
- Lightroom's plugin interface does not expose Color Grading wheels, Point Color or Calibration, so the assistant cannot set those directly.
- The assistant can create snapshots, but you must restore them yourself in Lightroom's Snapshots panel.
- Pictures shown to the assistant come from Lightroom's existing previews and can lag a moment behind the latest edit.
- Import, export and saved files only go to [folders you allowed](../README.md#setup) in the settings.
- Ratings and flags for many photos are proposed as a plan first and applied only after you review it.
