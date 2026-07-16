# Fork provenance (AGPL-3.0 source-availability hygiene)

This directory is a fork of the RustDesk desktop client, kept for the time-tracking &
billing project described in `../rustdesk-billing-build-plan.md`.

## Upstream pin
- **Upstream:** https://github.com/rustdesk/rustdesk
- **Tag:** `1.4.9` (latest stable at fork time)
- **Commit:** `6c578292e8ebbbec708b76986ba8c4bc7c509747`
- **License:** AGPL-3.0 — any distributed modified client must publish its source under AGPL-3.0.

## Toolchain pinned by upstream (do not drift)
- **Flutter (Linux desktop):** 3.24.5 (`FLUTTER_VERSION` in `.github/workflows/flutter-build.yml`)
- **flutter_rust_bridge:** 1.80.1 (`flutter/pubspec.yaml`)
- **vcpkg commit:** `120deac3062162151622ca4860575a33844ba10b` (`VCPKG_COMMIT_ID` in `.github/workflows/ci.yml`)
- **Rust:** no upstream pin; building with stable (currently 1.97.0)

## Modifications (keep this list current for AGPL)
- **None yet.** The client is currently an *unmodified* upstream build (Phase 1 gate).
- When product code is added, keep changes localized and list the touched files/commits here
  so the source-availability obligation stays cheap to satisfy. Billing tracking logic lives
  in clearly-identified files; the backend is a **separate program** in `../billing-backend/`
  (no RustDesk source copied into it).
