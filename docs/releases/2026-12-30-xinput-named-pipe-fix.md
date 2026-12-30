# Controller Hub dev release — 2026-12-30

## Fix

Restored native Windows named-pipe creation in the elevated universal XInput helper. The helper uses the canonical `\\.\pipe\` path while retaining the per-client SID security descriptor and client-process authentication.

## Validation

- Windows CI passed for the `dev` branch.
- Universal XInput helper build and verification passed.
- Rust regression tests and frontend build passed.
- Unsigned development NSIS validation installer built successfully.

## Runtime verification

The original client/helper named-pipe connection failure still requires confirmation in a real Windows application run after installation.
