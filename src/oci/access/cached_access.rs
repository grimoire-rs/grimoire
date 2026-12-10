// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The one cache layer wrapping an inner [`OciAccess`].
//!
//! Adapted from OCX `oci/index.rs` `ChainedIndex` + `ChainMode`, collapsed
//! to a single source plus a persistent [`TagCache`] and the
//! content-addressed [`BlobStore`]. There is no chained source list and no
//! platform-candidate handling — the routing matrix below is the whole
//! policy.
//!
//! | mode    | tag resolve (Query) | tag resolve (Resolve)         | blob fetch                 |
//! |---------|---------------------|-------------------------------|----------------------------|
//! | Offline | cache; miss ⇒ `Ok(None)` | cache; miss ⇒ `OfflineMiss` | store; miss ⇒ `OfflineMiss`|
//! | Online  | inner (fresh)       | inner (fresh); then write cache | store; miss ⇒ inner ⇒ store|
//!
//! A manifest is read by its pinned digest, store first in both modes: a
//! stored copy is used only when it re-hashes to the pin, otherwise it counts
//! as absent (refetched online, an offline miss).
//!
//! `Online` never reads the cached tag pointer — a floating tag always
//! reflects the registry. The cache is a write-through fallback for later
//! offline use, persisted for tag pointers only on `Resolve` (a pure
//! `Query` must not persist a pin). Blobs are content-addressed, so a
//! present blob is authoritative in either mode.

use async_trait::async_trait;

use super::super::access::{AccessMode, OciAccess, Operation, TagListing};
use super::error::{AccessError, AccessErrorKind};
use crate::oci::manifest::OciManifest;
use crate::oci::tag_cache::TagCache;
use crate::oci::{Digest, Identifier, PinnedIdentifier};
use crate::store::BlobStore;

/// An [`OciAccess`] that consults a persistent tag cache and blob store
/// before falling through to `inner`, routed by [`AccessMode`].
pub struct CachedAccess<A: OciAccess> {
    inner: A,
    tags: TagCache,
    blobs: BlobStore,
    mode: AccessMode,
}

impl<A: OciAccess> CachedAccess<A> {
    /// Wrap `inner` with the given cache, blob store, and routing mode.
    pub fn new(inner: A, tags: TagCache, blobs: BlobStore, mode: AccessMode) -> Self {
        Self {
            inner,
            tags,
            blobs,
            mode,
        }
    }

    fn io_err(id: &Identifier, source: std::io::Error) -> AccessError {
        AccessError::with_identifier(id.clone(), AccessErrorKind::Io { path: None, source })
    }
}

#[async_trait]
impl<A: OciAccess> OciAccess for CachedAccess<A> {
    async fn resolve_digest(&self, id: &Identifier, op: Operation) -> Result<Option<Digest>, AccessError> {
        // Digest-addressed input is immutable — no cache, no I/O.
        if let Some(digest) = id.digest() {
            return Ok(Some(digest));
        }

        match self.mode {
            AccessMode::Offline => {
                if let Some(digest) = self.tags.get(id).map_err(|e| Self::io_err(id, e))? {
                    return Ok(Some(digest));
                }
                match op {
                    Operation::Resolve => Err(AccessError::with_identifier(id.clone(), AccessErrorKind::OfflineMiss)),
                    Operation::Query => Ok(None),
                }
            }
            AccessMode::Online => {
                // Never read the cached pin; resolve fresh from the source
                // so a floating tag always reflects the registry. Persist a
                // successful pin only on a resolve (a pure query must not
                // write a tag pointer) for later offline use.
                match self.inner.resolve_digest(id, op).await? {
                    Some(digest) => {
                        if op == Operation::Resolve {
                            self.tags.put(id, &digest).map_err(|e| Self::io_err(id, e))?;
                        }
                        Ok(Some(digest))
                    }
                    None => Ok(None),
                }
            }
        }
    }

    async fn fetch_manifest(&self, id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
        let digest = id.digest();
        let identifier = id.as_identifier();
        // A manifest is addressed by its digest, so a stored copy is
        // authoritative once it re-hashes to the pin. The store trusts its
        // file names, so a damaged entry is treated as absent: refetched
        // online, a miss offline.
        match self.blobs.get(&digest) {
            Ok(Some(bytes)) if digest.algorithm().hash(&bytes) == digest => {
                return OciManifest::from_json(&bytes).map(Some).map_err(|e| {
                    AccessError::with_identifier(identifier.clone(), AccessErrorKind::InvalidManifest(e.0))
                });
            }
            Ok(_) => {}
            Err(e) => return Err(Self::io_err(identifier, e)),
        }
        if self.mode == AccessMode::Offline {
            return Err(AccessError::with_identifier(
                identifier.clone(),
                AccessErrorKind::OfflineMiss,
            ));
        }
        let Some(bytes) = self.inner.fetch_manifest_bytes(id).await? else {
            return self.inner.fetch_manifest(id).await;
        };
        // Stored under the pinned digest, so `put` verifies the registry
        // served the manifest the lock names before anything is cached.
        if let Err(e) = self.blobs.put(&digest, &bytes) {
            if e.kind() == std::io::ErrorKind::InvalidData {
                let actual = digest.algorithm().hash(&bytes);
                return Err(AccessError::with_identifier(
                    identifier.clone(),
                    AccessErrorKind::DigestMismatch {
                        expected: digest,
                        actual,
                    },
                ));
            }
            return Err(Self::io_err(identifier, e));
        }
        OciManifest::from_json(&bytes)
            .map(Some)
            .map_err(|e| AccessError::with_identifier(identifier.clone(), AccessErrorKind::InvalidManifest(e.0)))
    }

    /// Asks the source and never the store: [`Self::fetch_manifest`] answers by
    /// digest whatever repository asks, so only this says `id`'s repository
    /// serves its digest. `Ok(None)` offline, where no source can answer.
    async fn fetch_manifest_bytes(&self, id: &PinnedIdentifier) -> Result<Option<Vec<u8>>, AccessError> {
        if self.mode == AccessMode::Offline {
            return Ok(None);
        }
        let bytes = self.inner.fetch_manifest_bytes(id).await?;
        let digest = id.digest();
        match bytes.as_deref().map(|b| digest.algorithm().hash(b)) {
            Some(actual) if actual != digest => Err(AccessError::with_identifier(
                id.as_identifier().clone(),
                AccessErrorKind::DigestMismatch {
                    expected: digest,
                    actual,
                },
            )),
            _ => Ok(bytes),
        }
    }

    async fn fetch_blob(
        &self,
        repo: &Identifier,
        digest: &Digest,
        max_bytes: u64,
    ) -> Result<Option<Vec<u8>>, AccessError> {
        // Content-addressed: a present blob is authoritative. A cached blob
        // is already bounded and digest-verified, so the cap only needs to
        // gate the network delegate below.
        match self.blobs.get(digest) {
            Ok(Some(bytes)) => return Ok(Some(bytes)),
            Ok(None) => {}
            Err(e) => return Err(Self::io_err(repo, e)),
        }

        if self.mode == AccessMode::Offline {
            return Err(AccessError::with_identifier(repo.clone(), AccessErrorKind::OfflineMiss));
        }

        let Some(bytes) = self.inner.fetch_blob(repo, digest, max_bytes).await? else {
            return Ok(None);
        };

        // `RegistryClient` already digest-verifies; `BlobStore::put` also
        // verifies before writing, so a corrupt blob can never be cached.
        // Map the verification failure into the access taxonomy.
        if let Err(e) = self.blobs.put(digest, &bytes) {
            if e.kind() == std::io::ErrorKind::InvalidData {
                let actual = digest.algorithm().hash(&bytes);
                return Err(AccessError::with_identifier(
                    repo.clone(),
                    AccessErrorKind::DigestMismatch {
                        expected: digest.clone(),
                        actual,
                    },
                ));
            }
            return Err(Self::io_err(repo, e));
        }
        Ok(Some(bytes))
    }

    async fn list_tags(&self, id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
        if self.mode == AccessMode::Offline {
            return self.tags.get_tags(id).map_err(|e| Self::io_err(id, e));
        }
        match self.inner.list_tags(id).await? {
            Some(tags) => {
                self.tags.put_tags(id, &tags).map_err(|e| Self::io_err(id, e))?;
                Ok(Some(tags))
            }
            None => Ok(None),
        }
    }

    async fn list_tags_within(&self, id: &Identifier, max_bytes: usize) -> Result<Option<TagListing>, AccessError> {
        // The tag cache holds only tags this machine resolved: offline it would
        // pick a lower version than the registry holds, so a listing is a miss.
        if self.mode == AccessMode::Offline {
            return Err(AccessError::with_identifier(id.clone(), AccessErrorKind::OfflineMiss));
        }
        self.inner.list_tags_within(id, max_bytes).await
    }

    async fn list_catalog(&self, registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
        if self.mode == AccessMode::Offline {
            // No persistent catalog cache in Phase 3 — degrade to empty.
            return Ok(Vec::new().into());
        }
        self.inner.list_catalog(registry).await
    }

    async fn push_blob(&self, repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
        let digest = self.inner.push_blob(repo, bytes).await?;
        // Mirror the just-pushed blob into the content store so a
        // subsequent install resolves it from cache without a round-trip.
        if let Err(e) = self.blobs.put(&digest, bytes) {
            return Err(Self::io_err(repo, e));
        }
        Ok(digest)
    }

    async fn push_manifest(&self, repo: &Identifier, manifest: &OciManifest) -> Result<Digest, AccessError> {
        // Pure pass-through: a manifest push is authoritative and has no
        // cache representation in this milestone.
        self.inner.push_manifest(repo, manifest).await
    }

    async fn put_tag(&self, repo: &Identifier, tag: &str, manifest_digest: &Digest) -> Result<(), AccessError> {
        // Deliberately do NOT cache the tag pointer on push: a release is
        // authoritative, and `update` must re-resolve floating tags from
        // the registry rather than serve a stale just-written pin.
        self.inner.put_tag(repo, tag, manifest_digest).await
    }

    fn store_only(&self) -> Option<std::sync::Arc<dyn OciAccess>> {
        Some(std::sync::Arc::new(CachedAccess::new(
            Sourceless,
            self.tags.clone(),
            self.blobs.clone(),
            AccessMode::Offline,
        )))
    }
}

/// The source behind [`OciAccess::store_only`]: it holds nothing, so every
/// call that gets past the store is a miss.
struct Sourceless;

fn no_source() -> AccessError {
    AccessError::without_identifier(AccessErrorKind::OfflineMiss)
}

#[async_trait]
impl OciAccess for Sourceless {
    async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
        Err(no_source())
    }
    async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
        Err(no_source())
    }
    async fn fetch_blob(
        &self,
        _repo: &Identifier,
        _digest: &Digest,
        _max: u64,
    ) -> Result<Option<Vec<u8>>, AccessError> {
        Err(no_source())
    }
    async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
        Err(no_source())
    }
    async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
        Err(no_source())
    }
    async fn push_blob(&self, _repo: &Identifier, _bytes: &[u8]) -> Result<Digest, AccessError> {
        Err(no_source())
    }
    async fn push_manifest(&self, _repo: &Identifier, _manifest: &OciManifest) -> Result<Digest, AccessError> {
        Err(no_source())
    }
    async fn put_tag(&self, _repo: &Identifier, _tag: &str, _digest: &Digest) -> Result<(), AccessError> {
        Err(no_source())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oci::Algorithm;
    use crate::store::GrimPaths;
    use std::sync::Arc;
    use std::sync::Mutex;

    /// Minimal scripted mock used only for the cache-routing tests. The
    /// shared resolver-level `MockAccess` lives in `resolve/resolver.rs`;
    /// duplicating a tiny one here keeps this module's tests self-contained
    /// (DAMP over DRY for test scaffolding, per quality-core).
    struct CountingInner {
        digest: Digest,
        calls: Arc<Mutex<usize>>,
        blob: Vec<u8>,
    }

    #[async_trait]
    impl OciAccess for CountingInner {
        async fn resolve_digest(&self, _id: &Identifier, _op: Operation) -> Result<Option<Digest>, AccessError> {
            *self.calls.lock().unwrap() += 1;
            Ok(Some(self.digest.clone()))
        }
        async fn fetch_manifest(&self, _id: &PinnedIdentifier) -> Result<Option<OciManifest>, AccessError> {
            Ok(None)
        }
        async fn fetch_manifest_bytes(&self, _id: &PinnedIdentifier) -> Result<Option<Vec<u8>>, AccessError> {
            *self.calls.lock().unwrap() += 1;
            Ok(Some(self.blob.clone()))
        }
        async fn fetch_blob(
            &self,
            _repo: &Identifier,
            _digest: &Digest,
            _max_bytes: u64,
        ) -> Result<Option<Vec<u8>>, AccessError> {
            *self.calls.lock().unwrap() += 1;
            Ok(Some(self.blob.clone()))
        }
        async fn list_tags(&self, _id: &Identifier) -> Result<Option<Vec<String>>, AccessError> {
            Ok(Some(vec!["stable".to_string()]))
        }
        async fn list_catalog(&self, _registry: &str) -> Result<crate::oci::access::CatalogListing, AccessError> {
            Ok(vec!["acme/x".to_string()].into())
        }
        async fn push_blob(&self, _repo: &Identifier, bytes: &[u8]) -> Result<Digest, AccessError> {
            Ok(Algorithm::Sha256.hash(bytes))
        }
        async fn push_manifest(&self, _repo: &Identifier, _m: &OciManifest) -> Result<Digest, AccessError> {
            Ok(self.digest.clone())
        }
        async fn put_tag(&self, _repo: &Identifier, _tag: &str, _d: &Digest) -> Result<(), AccessError> {
            Ok(())
        }
    }

    fn paths() -> (tempfile::TempDir, TagCache, BlobStore) {
        let dir = tempfile::tempdir().unwrap();
        let p = GrimPaths::new(dir.path().join("home"));
        p.ensure_layout().unwrap();
        (dir, TagCache::new(p.tags_dir()), BlobStore::new(p.blobs_dir()))
    }

    fn id() -> Identifier {
        Identifier::parse("ghcr.io/acme/x:stable").unwrap()
    }

    #[tokio::test]
    async fn offline_cold_resolve_is_offline_miss() {
        let (_d, tags, blobs) = paths();
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: Algorithm::Sha256.hash(b"d"),
            calls: calls.clone(),
            blob: vec![],
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Offline);
        let err = access
            .resolve_digest(&id(), Operation::Resolve)
            .await
            .expect_err("cold offline resolve must fail");
        assert!(matches!(err.kind, AccessErrorKind::OfflineMiss));
        assert_eq!(*calls.lock().unwrap(), 0, "inner must not be contacted offline");
    }

    #[tokio::test]
    async fn offline_cold_query_is_none() {
        let (_d, tags, blobs) = paths();
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: Algorithm::Sha256.hash(b"d"),
            calls: calls.clone(),
            blob: vec![],
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Offline);
        assert_eq!(access.resolve_digest(&id(), Operation::Query).await.unwrap(), None);
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn offline_warm_tag_cache_hit_skips_inner() {
        let (_d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(b"d");
        tags.put(&id(), &digest).unwrap();
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: digest.clone(),
            calls: calls.clone(),
            blob: vec![],
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Offline);
        assert_eq!(
            access.resolve_digest(&id(), Operation::Resolve).await.unwrap(),
            Some(digest)
        );
        assert_eq!(*calls.lock().unwrap(), 0, "offline warm cache must not call inner");
    }

    /// The tag cache holds only tags this machine resolved, so offline it never
    /// stands in for a resolve's listing; online the registry answers.
    #[tokio::test]
    async fn a_listing_within_a_budget_is_never_served_from_the_tag_cache() {
        let (_d, tags, blobs) = paths();
        tags.put_tags(&id(), &["cached".to_string()]).unwrap();
        let inner = || CountingInner {
            digest: Algorithm::Sha256.hash(b"d"),
            calls: Arc::new(Mutex::new(0)),
            blob: vec![],
        };

        let offline = CachedAccess::new(inner(), tags.clone(), blobs.clone(), AccessMode::Offline);
        let err = offline
            .list_tags_within(&id(), 1024)
            .await
            .expect_err("an offline listing is a miss");
        assert!(matches!(err.kind, AccessErrorKind::OfflineMiss), "{err:?}");

        let online = CachedAccess::new(inner(), tags, blobs, AccessMode::Online);
        let listing = online.list_tags_within(&id(), 1024).await.unwrap().unwrap();
        assert_eq!((listing.tags, listing.complete), (vec!["stable".to_string()], true));
    }

    #[tokio::test]
    async fn online_ignores_stale_cache_and_resolves_fresh() {
        let (_d, tags, blobs) = paths();
        // Cache holds a STALE pin; the source has moved the tag forward.
        let stale = Algorithm::Sha256.hash(b"stale");
        let fresh = Algorithm::Sha256.hash(b"fresh");
        tags.put(&id(), &stale).unwrap();
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: fresh.clone(),
            calls: calls.clone(),
            blob: vec![],
        };
        let access = CachedAccess::new(inner, tags.clone(), blobs, AccessMode::Online);
        // Online must return the fresh source digest, not the cached pin.
        assert_eq!(
            access.resolve_digest(&id(), Operation::Resolve).await.unwrap(),
            Some(fresh.clone())
        );
        assert_eq!(*calls.lock().unwrap(), 1, "online must always contact inner");
        // The fresh pin is written through for later offline use.
        assert_eq!(tags.get(&id()).unwrap(), Some(fresh));
    }

    #[tokio::test]
    async fn digest_addressed_input_does_no_io() {
        let (_d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(b"d");
        let pinned = Identifier::parse(&format!("ghcr.io/acme/x@sha256:{}", digest.hex())).unwrap();
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: digest.clone(),
            calls: calls.clone(),
            blob: vec![],
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Offline);
        // Even offline + Resolve resolves with no error and no inner call.
        assert_eq!(
            access.resolve_digest(&pinned, Operation::Resolve).await.unwrap(),
            Some(digest)
        );
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn online_resolve_writes_cache_query_does_not() {
        let (_d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(b"d");
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: digest.clone(),
            calls: calls.clone(),
            blob: vec![],
        };
        let access = CachedAccess::new(inner, tags.clone(), blobs, AccessMode::Online);

        // Query: must not persist a pin.
        assert_eq!(
            access.resolve_digest(&id(), Operation::Query).await.unwrap(),
            Some(digest.clone())
        );
        assert_eq!(tags.get(&id()).unwrap(), None, "query must not write the cache");

        // Resolve: persists.
        assert_eq!(
            access.resolve_digest(&id(), Operation::Resolve).await.unwrap(),
            Some(digest.clone())
        );
        assert_eq!(tags.get(&id()).unwrap(), Some(digest));
    }

    const MANIFEST: &[u8] = br#"{"schemaVersion":2,"config":{"mediaType":"application/vnd.oci.empty.v1+json","digest":"sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a","size":2},"layers":[]}"#;

    /// The store holding a digest says nothing about which repository serves it.
    #[tokio::test]
    async fn manifest_bytes_come_from_the_source_with_the_digest_stored() {
        let (_d, tags, blobs) = paths();
        let bytes = b"{}".to_vec();
        let digest = Algorithm::Sha256.hash(&bytes);
        blobs.put(&digest, &bytes).unwrap();
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: digest.clone(),
            calls: calls.clone(),
            blob: bytes.clone(),
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Online);

        let served = access.fetch_manifest_bytes(&pinned_at(&digest)).await.unwrap();

        assert_eq!(served, Some(bytes));
        assert_eq!(*calls.lock().unwrap(), 1, "asked the source");
    }

    #[tokio::test]
    async fn manifest_bytes_offline_have_no_answer() {
        let (_d, tags, blobs) = paths();
        let bytes = b"{}".to_vec();
        let digest = Algorithm::Sha256.hash(&bytes);
        blobs.put(&digest, &bytes).unwrap();
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: digest.clone(),
            calls: calls.clone(),
            blob: bytes,
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Offline);

        assert_eq!(access.fetch_manifest_bytes(&pinned_at(&digest)).await.unwrap(), None);
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn manifest_bytes_that_hash_elsewhere_are_refused() {
        let (_d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(b"expected");
        let inner = CountingInner {
            digest: digest.clone(),
            calls: Arc::new(Mutex::new(0)),
            blob: b"served".to_vec(),
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Online);

        let err = access.fetch_manifest_bytes(&pinned_at(&digest)).await.unwrap_err();

        assert!(matches!(err.kind, AccessErrorKind::DigestMismatch { .. }), "{err}");
    }

    fn pinned_at(digest: &Digest) -> PinnedIdentifier {
        PinnedIdentifier::try_from(id().clone_with_digest(digest.clone())).unwrap()
    }

    /// Issue #166: an online manifest fetch leaves the raw bytes under the
    /// pinned digest, where `grim status` resolves the MCP descriptor offline.
    #[tokio::test]
    async fn online_manifest_fetch_caches_bytes_under_the_pin() {
        let (_d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(MANIFEST);
        let inner = CountingInner {
            digest: digest.clone(),
            calls: Arc::new(Mutex::new(0)),
            blob: MANIFEST.to_vec(),
        };
        let access = CachedAccess::new(inner, tags, blobs.clone(), AccessMode::Online);
        let manifest = access.fetch_manifest(&pinned_at(&digest)).await.unwrap().unwrap();
        assert!(manifest.layers.is_empty());
        assert_eq!(blobs.get(&digest).unwrap().as_deref(), Some(MANIFEST));
    }

    /// Overwrite the stored copy of `digest` with `bytes`, bypassing the
    /// store's verification, as bit rot or a hostile local write would.
    fn corrupt(dir: &tempfile::TempDir, digest: &Digest, bytes: &[u8]) {
        let (algorithm, hex) = digest.parts();
        let path = dir
            .path()
            .join("home")
            .join("blobs")
            .join(algorithm)
            .join(&hex[..2])
            .join(hex);
        std::fs::write(path, bytes).unwrap();
    }

    fn manifest_inner(digest: &Digest, calls: &Arc<Mutex<usize>>) -> CountingInner {
        CountingInner {
            digest: digest.clone(),
            calls: calls.clone(),
            blob: MANIFEST.to_vec(),
        }
    }

    #[tokio::test]
    async fn stored_manifest_is_served_without_the_registry_in_both_modes() {
        for mode in [AccessMode::Online, AccessMode::Offline] {
            let (_d, tags, blobs) = paths();
            let digest = Algorithm::Sha256.hash(MANIFEST);
            blobs.put(&digest, MANIFEST).unwrap();
            let calls = Arc::new(Mutex::new(0));
            let access = CachedAccess::new(manifest_inner(&digest, &calls), tags, blobs, mode);
            let manifest = access.fetch_manifest(&pinned_at(&digest)).await.unwrap().unwrap();
            assert!(manifest.layers.is_empty());
            assert_eq!(
                *calls.lock().unwrap(),
                0,
                "{mode:?}: a stored manifest must not reach the registry"
            );
        }
    }

    #[tokio::test]
    async fn offline_manifest_absent_from_the_store_is_an_offline_miss() {
        let (_d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(MANIFEST);
        let calls = Arc::new(Mutex::new(0));
        let access = CachedAccess::new(manifest_inner(&digest, &calls), tags, blobs, AccessMode::Offline);
        let err = access.fetch_manifest(&pinned_at(&digest)).await.unwrap_err();
        assert!(matches!(err.kind, AccessErrorKind::OfflineMiss), "{err:?}");
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn online_ignores_a_corrupted_stored_manifest_and_refetches() {
        let (d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(MANIFEST);
        blobs.put(&digest, MANIFEST).unwrap();
        corrupt(&d, &digest, br#"{"schemaVersion":2,"layers":[]}"#);
        let calls = Arc::new(Mutex::new(0));
        let access = CachedAccess::new(manifest_inner(&digest, &calls), tags, blobs, AccessMode::Online);
        let manifest = access.fetch_manifest(&pinned_at(&digest)).await.unwrap().unwrap();
        assert!(manifest.layers.is_empty());
        assert_eq!(*calls.lock().unwrap(), 1, "a corrupted entry must be refetched");
    }

    #[tokio::test]
    async fn offline_refuses_a_corrupted_stored_manifest_as_a_miss() {
        let (d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(MANIFEST);
        blobs.put(&digest, MANIFEST).unwrap();
        corrupt(&d, &digest, b"not the manifest");
        let calls = Arc::new(Mutex::new(0));
        let access = CachedAccess::new(manifest_inner(&digest, &calls), tags, blobs, AccessMode::Offline);
        let err = access.fetch_manifest(&pinned_at(&digest)).await.unwrap_err();
        assert!(matches!(err.kind, AccessErrorKind::OfflineMiss), "{err:?}");
        assert_eq!(*calls.lock().unwrap(), 0);
    }

    #[tokio::test]
    async fn manifest_bytes_off_the_pin_are_refused_and_not_cached() {
        let (_d, tags, blobs) = paths();
        let pin = Algorithm::Sha256.hash(b"some other manifest");
        let inner = CountingInner {
            digest: pin.clone(),
            calls: Arc::new(Mutex::new(0)),
            blob: MANIFEST.to_vec(),
        };
        let access = CachedAccess::new(inner, tags, blobs.clone(), AccessMode::Online);
        let err = access.fetch_manifest(&pinned_at(&pin)).await.unwrap_err();
        assert!(matches!(err.kind, AccessErrorKind::DigestMismatch { .. }), "{err:?}");
        assert_eq!(blobs.get(&pin).unwrap(), None);
    }

    #[tokio::test]
    async fn blob_cache_hit_skips_inner() {
        let (_d, tags, blobs) = paths();
        let payload = b"artifact tar".to_vec();
        let digest = Algorithm::Sha256.hash(&payload);
        blobs.put(&digest, &payload).unwrap();
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: digest.clone(),
            calls: calls.clone(),
            blob: payload.clone(),
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Online);
        assert_eq!(
            access.fetch_blob(&id(), &digest, u64::MAX).await.unwrap(),
            Some(payload)
        );
        assert_eq!(*calls.lock().unwrap(), 0, "warm blob cache must not call inner");
    }

    #[tokio::test]
    async fn blob_digest_mismatch_is_error() {
        let (_d, tags, blobs) = paths();
        // The inner returns bytes that do NOT hash to the requested digest.
        let requested = Algorithm::Sha256.hash(b"expected");
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: requested.clone(),
            calls: calls.clone(),
            blob: b"corrupt".to_vec(),
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Online);
        let err = access
            .fetch_blob(&id(), &requested, u64::MAX)
            .await
            .expect_err("mismatched blob must error");
        assert!(matches!(err.kind, AccessErrorKind::DigestMismatch { .. }));
    }

    #[tokio::test]
    async fn offline_blob_cold_is_offline_miss() {
        let (_d, tags, blobs) = paths();
        let digest = Algorithm::Sha256.hash(b"d");
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: digest.clone(),
            calls: calls.clone(),
            blob: vec![],
        };
        let access = CachedAccess::new(inner, tags, blobs, AccessMode::Offline);
        let err = access
            .fetch_blob(&id(), &digest, u64::MAX)
            .await
            .expect_err("cold offline blob must fail");
        assert!(matches!(err.kind, AccessErrorKind::OfflineMiss));
    }

    #[tokio::test]
    async fn the_store_only_view_serves_the_store_and_misses_without_the_network() {
        let (_d, tags, blobs) = paths();
        let payload = b"artifact tar".to_vec();
        let stored = Algorithm::Sha256.hash(&payload);
        blobs.put(&stored, &payload).unwrap();
        let absent = Algorithm::Sha256.hash(b"never fetched");
        let calls = Arc::new(Mutex::new(0));
        let inner = CountingInner {
            digest: stored.clone(),
            calls: calls.clone(),
            blob: payload.clone(),
        };
        let view = CachedAccess::new(inner, tags, blobs, AccessMode::Online)
            .store_only()
            .expect("a cached access keeps a store");

        assert_eq!(view.fetch_blob(&id(), &stored, u64::MAX).await.unwrap(), Some(payload));
        let err = view
            .fetch_blob(&id(), &absent, u64::MAX)
            .await
            .expect_err("a blob the store lacks is a miss, never a fetch");
        assert!(matches!(err.kind, AccessErrorKind::OfflineMiss));
        assert_eq!(*calls.lock().unwrap(), 0, "the source must not be contacted");
    }
}
