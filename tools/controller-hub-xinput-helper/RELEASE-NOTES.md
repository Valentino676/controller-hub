# XInput Helper — dev release notes

## Named-pipe server fix

The elevated universal XInput helper now creates its named-pipe server using the native Windows `CreateNamedPipeW` API and the canonical `\\.\pipe\` path. The per-client SID security descriptor and client-process authentication remain in place.

## Validation

The Windows dev CI run for the implementation commit passed: helper build and verification, Rust regression tests, frontend build, dev updater configuration, and unsigned development NSIS installer build.

## Runtime verification

A real Windows launch is still required to confirm that the client connects to the elevated helper and that the original named-pipe timeout is resolved.
