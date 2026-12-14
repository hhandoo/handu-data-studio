//! GitHub Releases based updater.
//!
//! The pipeline is split into independent, individually tested stages:
//!
//! | Stage                  | Module        |
//! |------------------------|---------------|
//! | Release source config  | [`config`]    |
//! | Release discovery      | [`github`]    |
//! | Version comparison     | [`version`]   |
//! | Artifact selection     | [`artifact`]  |
//! | Signed checksums       | [`manifest`]  |
//! | Download + verify      | [`download`]  |
//! | Offer decision         | [`check`]     |
//! | Installer handoff      | [`install`]   |
//! | Schedule / preferences | [`schedule`]  |
//!
//! Security model (ADR-0007): each release publishes `SHA256SUMS` and
//! `SHA256SUMS.sig` (Ed25519 over the exact manifest bytes). The verifying key
//! is compiled into the application. An artifact is only ever handed to an
//! installer as a [`download::VerifiedArtifact`], a type that can only be
//! constructed by successful signature *and* checksum verification.

pub mod artifact;
pub mod check;
pub mod config;
pub mod download;
pub mod error;
pub mod github;
pub mod http;
pub mod install;
pub mod manifest;
pub mod schedule;
pub mod version;

pub use error::{UpdaterError, UpdaterResult};
