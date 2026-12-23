# GTA V vehicle reference data import

## Scope

Controller Hub starts with GTA V **Legacy** as its reference edition because FiveM Legacy is the initial runtime target. Enhanced remains a separate, optional comparison dataset. Never merge values from the two editions silently.

The reference database is static prior knowledge. It does not provide live vehicle speed, RPM, gear, throttle, brake, or server-overridden handling values. Runtime telemetry and locally learned FiveM calibration must be stored separately from this source data.

## Source files

The first importer target is extracted XML META data:
- `vehicles.meta`: model names, handling IDs, vehicle class and audio name hashes where present.
- `handling.meta`: handling values associated with handling IDs.

Files may be nested in DLC archives. Extract the relevant files from the user's own GTA V Legacy installation with a compatible archive tool; do not modify the originals. Binary YMT or other packed formats are a later adapter step and must be converted to readable XML before import.

## Data integrity

Each import records edition, optional build, source file names and SHA-256 hashes. Model names are unique within one edition/build. Numeric values must be finite and within conservative sanity bounds. Unknown or absent fields remain absent; do not fill them with guessed defaults.

## Planned pipeline

1. Parse the source META XML off the controller/HID threads.
2. Resolve `vehicles.meta` handling IDs to `handling.meta` records.
3. Validate and report skipped/duplicate/unresolved records.
4. Persist the immutable Legacy reference database.
5. Keep Enhanced imports in a separate namespace.
6. Apply locally observed FiveM deviations as a separate calibration layer with source, confidence and timestamps.

## User-provided data needed later

When the importer is ready, request the extracted Legacy `vehicles.meta` and `handling.meta` files (or a ZIP containing those files and their source paths). No GTA files are required to develop the schema and importer infrastructure.
