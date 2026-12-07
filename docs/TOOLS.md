# Tools

Lightroom MCP gives your assistant 65 tools. You do not call them yourself; you ask in plain language and the assistant picks. This page lists what is available.

## Find and look

| Tool | What it does |
| --- | --- |
| `search_photos` | Find photos by camera, lens, exposure, rating, flag, label, file type, edits, folder, collection, keywords, date or text. |
| `get_selected_photos` | Lists the photos you have selected in Lightroom. Empty if none are selected. |
| `resolve_photo` | Find one exact photo by its file name, path or ID. |
| `get_photo_metadata` | Read a photo's camera data, location, keywords and develop settings. |
| `get_develop_settings` | Read the current Develop slider settings for one or more photos. |
| `get_photo_preview` | Get a JPEG preview of a photo without changing the selection. Its long edge never exceeds `size`. |
| `create_contact_sheet` | Make one grid image of several photos so you can compare them. |
| `analyze_photos` | Measure exposure, focus and near-duplicates for up to 200 photos at once and group them into scenes and edit groups, so one representative per group can be checked and edited. Uses Lightroom previews, no images sent. |

## Edit

| Tool | What it does |
| --- | --- |
| `set_develop_settings` | Change Develop sliders on one photo or many, including Color Grading, B&W mix, Calibration and lens corrections, then check each result. One group of photos can get the same settings with per-photo exposure offsets, and `relative` adds to the current values. |
| `apply_look` | Apply one of ten built-in looks (curves, colour, grain) at a chosen strength, leaving exposure, white balance and basic tone as they are. |
| `apply_auto_adjustments` | Apply Lightroom's Auto tone and/or Auto white balance to photos without changing your selection. |
| `match_reference` | Bring up to 20 photos toward the look of 1 to 5 reference photos. The references can be catalog photos or JPEG files in an allowed folder. It measures on your computer and compares only the color classes (neutral tones by lightness, colors by hue) that both the reference and the photo show. It changes only exposure, contrast, temperature, tint, and vibrance or saturation, within fixed limits per match (exposure ±1 stop, contrast ±30, temperature ±15%, tint ±15, vibrance or saturation ±25), and reports when a limit was reached. It re-measures after each change, for up to three rounds, and keeps only steps that measured closer. It reports what changed, what difference is left and how much the photos have in common. When the photos share too little, it changes nothing and returns its proposal with a warning. `suggest_only` proposes settings without changing anything. `strength` sets how far to go. |
| `set_lens_blur` | Read or set Lens Blur (amount, focal range, bokeh shape, cat eye and highlights boost), or turn it off. Needs Lightroom Classic 13.3 or newer. |
| `apply_denoise` | Apply AI Denoise, or change its amount. One photo per call. Needs Lightroom Classic 15 or newer. |
| `copy_develop_settings` | Copy develop settings from one photo to others, all or chosen ones. |
| `capture_edit_baseline` | Save a photo's starting look so later edits can be compared with it. |
| `compare_photo_edit` | Show the starting, last accepted and current versions side by side. |
| `accept_edit_comparison` | Mark the reviewed version as the reference for the next edit. |
| `create_snapshot` | Save a named snapshot of a photo's current edit in Lightroom. |
| `list_snapshots` | List the snapshots saved on one photo. |
| `apply_snapshot` | Restore a photo to one of its snapshots, then check the result. |
| `delete_snapshot` | Delete one snapshot from a photo, only when you ask. The current edit is untouched. |

## Presets

| Tool | What it does |
| --- | --- |
| `list_develop_presets` | Without arguments, list preset folders with counts. With `folder` and/or `query` (part of a name), list matching presets with their UUID, paged by `limit` and `offset`. |
| `get_develop_preset` | Show what a preset changes, without applying it. |
| `compare_develop_presets` | Show the differences between two presets. |
| `apply_develop_preset` | Apply a chosen preset to photos, with optional snapshots first. |
| `create_develop_preset` | Save chosen develop settings as a new named preset. Never overwrites. |
| `export_develop_preset` | Copy a preset file to an allowed folder without overwriting. |

## Masks and local adjustments

| Tool | What it does |
| --- | --- |
| `list_masks` | List the masks on one photo. |
| `create_mask` | Add a subject, sky, background or people mask (people needs Lightroom Classic 12 or newer and fails with a clear message when no people are found), or a radial or linear mask; or add, subtract or intersect a subject, sky, background or people mask on an existing mask. Brush, object, landscape and range masks are not available. Positions are fractions of the photo as displayed (after rotation and crop); linear `angle` 0 is strongest at the top, fading downward. |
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
| `apply_photo_decisions` | Plan ratings and flags for many photos (one decision can cover a group), then apply them after review. |
| `set_metadata` | Edit caption, credit, contact, rights and workflow text. Blank clears a field. |
| `set_location` | Edit location text such as city, state and country. Blank clears a field. |
| `set_gps` | Set a photo's GPS coordinates, keeping its altitude unless you change it. |

## Keywords and collections

| Tool | What it does |
| --- | --- |
| `list_keywords` | List keywords and their paths, filtered by parent or search text. |
| `set_keywords` | Add or remove keywords on chosen photos. Missing keywords are created. |
| `rename_keyword` | Rename one keyword, unless the new name clashes with a sibling. |
| `list_collections` | List collections, smart collections and sets with their IDs and full paths. |
| `list_folders` | Show the catalog's folder tree with photo counts. |
| `get_collection_photos` | List the photos in a collection, a page at a time. |
| `create_collection` | Make a new collection or set, creating any missing sets above it. |
| `create_virtual_copy` | Make a virtual copy of photos, optionally named. Your selection is restored afterwards. |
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
- The assistant can set Color Grading wheels, the B&W mix and Calibration. Point Color is not exposed by Lightroom's plugin interface.
- The assistant can create, list, restore and (when you ask) delete snapshots.
- Each assistant edit appears in Lightroom's History panel with a name starting "Lightroom MCP:".
- Results are kept short so the assistant spends less time reading them: photos are identified by Lightroom's number, edits report only what changed, and the full Develop settings are read only when asked for.
- Pictures shown to the assistant come from Lightroom's existing previews and can lag a moment behind the latest edit.
- Import, export and saved files only go to [folders you allowed](../README.md#setup) in the settings.
- Ratings and flags for many photos are proposed as a plan first and applied only after you review it.
