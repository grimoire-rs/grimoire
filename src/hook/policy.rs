// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 The Grimoire Authors

//! The resolved hook arming policy — the value that carries this invocation's
//! consent answer and the C-023 non-interactive contract *down* to the
//! convergence seam, without carrying the prompt with it.
//!
//! ## Why this type exists at all
//!
//! [`crate::hook::trust::arming`] is pure and takes an [`ArmingQuery`] whose
//! fields are all borrowed or scalar. That is the right shape for a decision
//! function and the wrong shape for a value that has to travel from a command's
//! `run` down through `InstallTarget` into `install_one` and `hook_registrar`.
//! This type owns the invocation-level half so the per-artifact half can be
//! computed per query.
//!
//! ## Policy travels down; consent stays up
//!
//! Everything here is **pure** — no terminal, no record write, no clock. The
//! interactive half ([`crate::hook::trust::prompt_for_workspace`] and
//! [`crate::hook::consent::record`]) lives at the mutating command boundary, in
//! [`crate::command::hook_consent`], and its *result* re-enters this type
//! through [`HookPolicy::adopt_consent`]. That asymmetry is the whole design:
//!
//! - a **read-only** command (`grim status`, `grim search`, `grim context`)
//!   resolves an [`InstallTarget`](crate::install::target::InstallTarget) whose
//!   policy is `None` and never constructs a `HookPolicy` at all, so there is no
//!   code path from those commands to a prompt — and, since the prompt is the
//!   only read-only-reachable writer, no path from them to a consent record
//!   either. `grim status` answers the same question through its own read-only
//!   projection over [`crate::hook::consent::evaluate`];
//! - a **mutating** command resolves one policy per invocation, prompts at most
//!   **once**, and hands the resulting value down.
//!
//! ## The ladder is invocation-level; three inputs are per-artifact
//!
//! The consent *answer* (absent / granted / drifted) is evaluated once per
//! invocation, but a grant never extends past the record it came from:
//! [`HookPolicy::verdict`] takes the binding name and the `&LockedSource` for
//! three reasons, and they are the only per-artifact inputs:
//!
//! 1. a [`LockedSource::Path`] artifact answers `None` — see below;
//! 2. the transport gate reads the artifact's **pinned registry host**;
//! 3. a workspace-consent grant arms a hook only if its
//!    [`consent_key_for`](super::consent::consent_key_for) is in the loaded record.
//!    The answer is evaluated against whatever set the caller declared — empty
//!    for `grim uninstall`, one entry for `grim add` — while convergence arms
//!    every hook in install state the lock declares; without this check a
//!    hook that only `--trust-workspace` ever armed re-armed on the next unrelated
//!    command.
//!
//! ## A path-sourced hook can never arm
//!
//! Unchanged, and deliberately not revisited under workspace consent: `grim
//! install <path>` refuses `ArtifactKind::Hook` up front, and
//! [`HookPolicy::verdict`] answers `None` for a path source, which every caller
//! treats as *not armed*. Widening that is a separate decision with its own
//! threat argument, not a side effect of moving the consent axis.

use std::path::{Path, PathBuf};

use crate::config::declaration::{ExperimentalOptions, RegistryConfig};
use crate::config::scope::{ConfigScope, Invocation};
use crate::lock::locked_source::LockedSource;
use crate::oci::ArtifactKind;
use crate::oci::access::registry_client::{plain_http_hosts_with, registry_host};

use std::collections::BTreeSet;

use super::consent::{self, Consent, ConsentRecord, DeclaredKeys, consent_key_for, keys_of};
use super::trust::{Arming, ArmingQuery, GrantSource, Interactivity, NotArmedReason, is_loopback};
use crate::install::native::NativeField;

/// The invocation-level hook arming policy: the feature flag, the
/// per-invocation escape, whether grim may ask, the resolved scope and
/// workspace, this workspace's consent answer, and the set of hosts that would
/// be reached over plain HTTP.
///
/// Cheap to clone (a handful of scalars plus two small owned collections)
/// because it rides [`InstallTarget`](crate::install::target::InstallTarget),
/// which is `Clone`.
#[derive(Debug, Clone)]
pub struct HookPolicy {
    /// This kind's `[options.experimental]` flag for the resolved scope. Config
    /// only — there is deliberately no environment form, so nothing in a cloned
    /// repository can flip it.
    feature_enabled: bool,
    /// The kind this policy answers for, [`ArtifactKind::Hook`] unless
    /// [`ConsentPolicies::new`] built it. Picks the key a binding is looked up
    /// under, and whether a covered binding converges beside an uncovered one.
    kind: ArtifactKind,
    /// The `--trust-workspace` / `--no-trust-workspace` pair on this one invocation,
    /// resolved to one tri-state. `None` when neither was typed.
    flag: Option<bool>,
    /// Whether grim may prompt. Classified **once**, at the command boundary,
    /// by [`crate::hook::trust::interactivity`].
    interactivity: Interactivity,
    /// The resolved scope. [`ConfigScope::Global`] arms without a record.
    scope: ConfigScope,
    /// The workspace consent was evaluated for. Carried so the prompt and the
    /// record write name the same directory the verdict was computed against —
    /// two spellings of "which workspace" is the defect class this whole
    /// subsystem keeps re-recording.
    workspace: PathBuf,
    /// Every host that would be fetched over plain HTTP: the always-on loopback
    /// forms, every host in `GRIM_INSECURE_REGISTRIES`, and every host an
    /// authored `[[registries]]` entry in **either** scope declares `insecure`.
    ///
    /// Resolved once in [`Self::new`] so the environment is read at the command
    /// boundary and never inside a verdict. **Both scopes on purpose** (finding
    /// W2): a project `grimoire.toml` can downgrade a host the victim's global
    /// config declared, and under the transport gate that direction is
    /// fail-safe — a cloned repository can only stop its own hook from arming.
    plain_http_hosts: Vec<String>,
    /// This workspace's consent answer, evaluated once at the command boundary.
    consent: Consent,
    /// The keys the loaded consent record covers — the only hooks a
    /// workspace-consent grant may arm. Empty unless the caller supplied the
    /// record through [`Self::with_consented`] or [`Self::adopt_consent`], so a
    /// policy built without one arms nothing on consent.
    consented: BTreeSet<String>,
    /// The consent keys of this kind the invocation declares, which [`Self::consent`]
    /// was judged against. Read by `grim add`'s gesture to tell whether its record
    /// covers every one; empty when the builder had no declaration.
    declared: BTreeSet<String>,
    /// Binding names of the hooks the lock declares, when the builder read one.
    /// `grim remove` keeps the install record and the payload, so a record
    /// outside this set must not arm under any grant, `--trust-workspace` included.
    locked: Option<BTreeSet<String>>,
    /// Whether the one-time prompt was **accepted** on this run.
    ///
    /// Reported as [`GrantSource::ConsentPrompt`] rather than folded silently
    /// into [`GrantSource::WorkspaceConsent`], so the user can tell consent they
    /// just gave from consent that was already recorded — which is the whole
    /// reason that variant exists.
    granted_now: bool,
    /// Whether the one-time prompt was **declined** on this run.
    ///
    /// Distinguishes [`NotArmedReason::ConsentDeclined`] from
    /// [`NotArmedReason::NoTtyToAsk`]: "you said no" and "nobody could be asked"
    /// have different remedies, and a single message would name the wrong one.
    declined_now: bool,
    /// The entries this run's gesture or accepted prompt added to the record.
    added_now: BTreeSet<String>,
    /// The `grim` a hook's not-armed remedy names. [`Self::new`] knows only
    /// global from project, so a caller with a resolved scope sets it through
    /// [`Self::naming`] for a `--config` run.
    invocation: Invocation,
    /// The policy for the native fields of skills, rules and agents, carried
    /// beside the hook policy because every mutating command already attaches
    /// that one to its target. `None` on the native policy itself.
    native: Option<Box<HookPolicy>>,
    /// Why `GRIM_HOME` may not supply a consent record, set on the native
    /// policy only: a record the repository could carry answers for nobody.
    home_refusal: Option<crate::install::hook_registrar::ArmRefusal>,
}

/// What a remedy that repeats `--trust-workspace` says the flag also does.
pub(crate) const FLAG_ALSO_GRANTS: &str =
    "`--trust-workspace` also arms every hook and applies every settings package this workspace was not consented for";

impl HookPolicy {
    /// Build the policy for one invocation.
    ///
    /// `registries` must carry the authored entries from **both** config scopes
    /// (untagged — the scope tag existed only for the withdrawn B4 precedence
    /// table). They are read for one thing only: which hosts an authored
    /// `insecure = true` moves to plain HTTP.
    pub fn new(
        feature_enabled: bool,
        flag: Option<bool>,
        interactivity: Interactivity,
        scope: ConfigScope,
        workspace: &Path,
        registries: &[RegistryConfig],
        consent: Consent,
    ) -> Self {
        // Once, here, rather than per verdict: this is the only environment read
        // on the arming path, and `trust::arming` must stay pure.
        let declared: Vec<String> = registries
            .iter()
            .filter(|rc| rc.insecure)
            .filter_map(|rc| rc.oci.as_deref())
            .map(|locator| registry_host(locator).to_string())
            .collect();
        Self {
            feature_enabled,
            kind: ArtifactKind::Hook,
            flag,
            interactivity,
            scope,
            workspace: workspace.to_path_buf(),
            plain_http_hosts: plain_http_hosts_with(&declared),
            consent,
            consented: BTreeSet::new(),
            declared: BTreeSet::new(),
            locked: None,
            granted_now: false,
            declined_now: false,
            added_now: BTreeSet::new(),
            native: None,
            home_refusal: None,
            invocation: match scope {
                ConfigScope::Global => Invocation::GLOBAL,
                ConfigScope::Project => Invocation::WALKED,
            },
        }
    }

    /// Attach the keys the loaded consent record covers. Only these can arm on
    /// workspace consent — see the module doc, per-artifact input 3.
    #[must_use]
    pub fn with_consented(mut self, consented: BTreeSet<String>) -> Self {
        self.consented = consented;
        self
    }

    /// Attach the consent keys this policy's consent answer was judged against.
    #[must_use]
    pub fn with_declared(mut self, declared: BTreeSet<String>) -> Self {
        self.declared = declared;
        self
    }

    /// The consent keys this invocation declares, see [`Self::with_declared`].
    pub fn declared(&self) -> &BTreeSet<String> {
        &self.declared
    }

    /// Add hook binding names the lock declares; only these may arm. Unions,
    /// so a command whose new lock is not yet saved can add it to the one on
    /// disk.
    #[must_use]
    pub fn with_locked(mut self, bindings: BTreeSet<String>) -> Self {
        self.locked.get_or_insert_with(BTreeSet::new).extend(bindings);
        self
    }

    /// Name `grim` in every remedy a convergence under this policy prints.
    #[must_use]
    pub fn naming(mut self, grim: Invocation) -> Self {
        if let Some(native) = self.native.as_deref_mut() {
            native.invocation = grim.clone();
        }
        self.invocation = grim;
        self
    }

    /// Carry the native-field policy beside this one.
    #[must_use]
    pub fn with_native(mut self, native: HookPolicy) -> Self {
        self.native = Some(Box::new(native));
        self
    }

    /// Refuse every native verdict, a repo-resident record being no consent:
    /// `consented` is dropped so nothing can arm from it either.
    pub fn refuse_home(&mut self, refusal: crate::install::hook_registrar::ArmRefusal) {
        self.home_refusal = Some(refusal);
        self.consented.clear();
    }

    /// The native-field policy, `None` when no mutating boundary attached one.
    pub fn native(&self) -> Option<&HookPolicy> {
        self.native.as_deref()
    }

    /// [`Self::native`], to fold an accepted answer into it.
    pub fn native_mut(&mut self) -> Option<&mut HookPolicy> {
        self.native.as_deref_mut()
    }

    /// Whether native keys may reach a client at all: `[options.experimental]
    /// native_keys` is on. Only meaningful on the native policy.
    pub fn native_enabled(&self) -> bool {
        self.feature_enabled
    }

    /// The decision for one skill, rule or agent package whose content holds
    /// gated native fields, on the same ladder as every gated kind.
    ///
    /// `entry` is the record entry, `None` for a path source: no record can
    /// name it, so only `--trust-workspace` (or global scope) arms it. A
    /// registry package is covered when the record holds its exact entry, so a
    /// version that adds a gated field is a new question.
    pub fn native_verdict(&self, entry: Option<&str>, registry: Option<&str>) -> Arming {
        // The refusal outranks the flag pair; only a flag that is off reads first.
        if let Some(refusal) = self.home_refusal
            && self.feature_enabled
        {
            return Arming::NotArmed(NotArmedReason::GrimHomeRefused(refusal));
        }
        let covered = entry.is_some_and(|key| self.consented.contains(key));
        let own_answer = covered.then_some(Consent::Granted);
        let base = super::trust::arming(&ArmingQuery {
            feature_enabled: self.feature_enabled,
            flag: self.flag,
            scope: self.scope,
            insecure_transport: registry.is_some_and(|locator| self.insecure_transport(locator)),
            consent: own_answer.as_ref().unwrap_or(&self.consent),
            interactivity: self.interactivity,
        });
        match base {
            // A path source cannot be recorded, so it is never asked about.
            Arming::ConsentRequired if entry.is_none() => Arming::NotArmed(NotArmedReason::NoTtyToAsk),
            Arming::Armed(GrantSource::WorkspaceConsent) if !covered => Arming::NotArmed(if entry.is_none() {
                NotArmedReason::NoTtyToAsk
            } else {
                NotArmedReason::ConsentDrifted
            }),
            Arming::ConsentRequired if self.declined_now => Arming::NotArmed(NotArmedReason::ConsentDeclined),
            Arming::Armed(GrantSource::WorkspaceConsent) if self.granted_now => {
                Arming::Armed(GrantSource::ConsentPrompt)
            }
            other => other,
        }
    }

    /// This policy with the flag pair withheld, so the consent record alone
    /// answers: what a run without `--trust-workspace` would arm.
    #[must_use]
    pub(crate) fn without_flag(&self) -> Self {
        Self {
            flag: None,
            ..self.clone()
        }
    }

    /// Whether this run's `--trust-workspace` alone arms `binding`: the verdict
    /// is the flag's, and the consent record would not arm it. A plain install
    /// then leaves it, and every other hook, disarmed.
    pub(crate) fn armed_by_flag_alone(&self, binding: &str, source: &LockedSource) -> bool {
        self.verdict(binding, source) == Some(Arming::Armed(GrantSource::TrustHooksFlag))
            && !matches!(self.without_flag().verdict(binding, source), Some(Arming::Armed(_)))
    }

    /// The `grim` a remedy names: what [`Self::naming`] set, else this scope's
    /// flag-only form.
    pub fn invocation(&self) -> &Invocation {
        &self.invocation
    }

    /// Whether `[options.experimental] hooks` is on for this scope.
    ///
    /// Read by the install-time skip so its warning can name the feature flag
    /// rather than the consent gate — the two have different remedies and a
    /// single "not armed" line would point the user at the wrong one.
    pub fn feature_enabled(&self) -> bool {
        self.feature_enabled
    }

    /// Why nothing of this kind applies while its flag is off, naming the flag
    /// of this policy's scope through its invocation: at global scope that is
    /// `grim --global`, because the project flag does not cover it.
    pub(crate) fn feature_off_message(&self) -> String {
        not_armed_message(self.kind, NotArmedReason::FeatureOff, &self.invocation)
    }

    /// Whether this run was told no: a declined prompt or a typed refusal.
    pub(crate) fn declined(&self) -> bool {
        self.flag == Some(false) || self.declined_now
    }

    /// This workspace's consent answer, for the caller that has to decide
    /// whether to prompt and what to name in the question.
    pub fn consent(&self) -> &Consent {
        &self.consent
    }

    /// Fold an **accepted** prompt back in; `recorded` is the full set the
    /// record now holds, and becomes the set a grant may arm.
    ///
    /// Called once, after the consent pass, by the command boundary that
    /// recorded the answer, so the write already succeeded and no re-read runs:
    /// a failed write is a decline, since consent that could not be recorded
    /// would arm again next run with no record of why. `grim add` adopts what
    /// its write recorded, or the record as it stands when the write failed
    /// ([`gesture`](crate::command::hook_consent::gesture)).
    pub fn adopt_consent(&mut self, recorded: BTreeSet<String>) {
        self.consent = Consent::Granted;
        self.consented = recorded;
        self.granted_now = true;
    }

    /// Record that this run's prompt was declined.
    ///
    /// Changes only the *reported reason*, never the verdict: a declined
    /// workspace was already un-consented, so it was never going to arm. What
    /// this buys is a message that says "you declined" instead of "no terminal
    /// to ask on" — two states with two different remedies.
    pub fn record_decline(&mut self) {
        self.declined_now = true;
    }

    /// Whether `binding` from `source` is covered by a record entry an earlier
    /// run wrote: the entry exists and this run's gesture did not add it.
    pub fn covered_by_earlier_entry(&self, binding: &str, source: &LockedSource) -> bool {
        consent_key_for(self.kind, binding, source)
            .is_some_and(|key| self.consented.contains(&key) && !self.added_now.contains(&key))
    }

    /// Whether this artifact's pinned registry would be fetched over routable
    /// plain HTTP — the transport gate's input (W8 · S2-2 · T2).
    ///
    /// Loopback is checked first and exempts unconditionally: it has no network
    /// position for a wire substitution to occupy, and it is the acceptance
    /// suite's own registry.
    fn insecure_transport(&self, locator: &str) -> bool {
        if is_loopback(locator) {
            return false;
        }
        let host = registry_host(locator);
        self.plain_http_hosts
            .iter()
            .any(|plain| plain.eq_ignore_ascii_case(host))
    }

    /// The arming verdict for hook `binding` from one locked source, or `None`
    /// when the source carries no registry pin.
    ///
    /// `None` is *not* "armed" and *not* an error: a path source has no pinned
    /// registry, so neither the transport gate nor the consented-set key is
    /// defined for it (see the module doc). Every caller treats it as not armed.
    pub fn verdict(&self, binding: &str, source: &LockedSource) -> Option<Arming> {
        let pinned = source.pinned()?;
        let covered = consent_key_for(self.kind, binding, source).is_some_and(|key| self.consented.contains(&key));
        // A package answers for itself: a record that misses one package gates
        // that package while the covered ones converge. Hooks keep their
        // all-or-none answer, so one new hook gates the covered ones too.
        let own_answer = (self.kind != ArtifactKind::Hook && covered).then_some(Consent::Granted);
        let base = super::trust::arming(&ArmingQuery {
            feature_enabled: self.feature_enabled,
            flag: self.flag,
            scope: self.scope,
            insecure_transport: self.insecure_transport(pinned.registry()),
            consent: own_answer.as_ref().unwrap_or(&self.consent),
            interactivity: self.interactivity,
        });
        // This run's own answer refines the reported verdict and never widens
        // it, so no rewrite may reach past `--trust-workspace` or the transport gate.
        Some(match base {
            Arming::ConsentRequired if self.declined_now => Arming::NotArmed(NotArmedReason::ConsentDeclined),
            // A decline skips the whole settings or mod phase, covered packages
            // included. A covered hook stays armed: disarming it would change a
            // file, and the prompt promises a decline changes none.
            Arming::Armed(GrantSource::WorkspaceConsent) if self.declined_now && self.kind != ArtifactKind::Hook => {
                Arming::NotArmed(NotArmedReason::ConsentDeclined)
            }
            // A grant reaches only what its record names: a record that does
            // not cover this binding is the drifted state for it.
            Arming::Armed(GrantSource::WorkspaceConsent) if !covered => {
                Arming::NotArmed(NotArmedReason::ConsentDrifted)
            }
            // Only the workspace source: `--trust-workspace` keeps reporting the
            // flag rather than claiming a record it did not write.
            Arming::Armed(GrantSource::WorkspaceConsent) if self.granted_now => {
                Arming::Armed(GrantSource::ConsentPrompt)
            }
            other => other,
        })
    }

    /// Whether hooks from `source` may arm **right now**, with no further
    /// question asked.
    ///
    /// This is the predicate [`crate::install::hook_registrar`]'s desired-set
    /// projection takes, and it is deliberately conservative:
    /// [`Arming::ConsentRequired`] answers `false`. By the time convergence
    /// runs, the consent pass at the command boundary has already prompted and
    /// (on acceptance) folded the answer in through [`Self::adopt_consent`], so
    /// a surviving `ConsentRequired` means the question was never asked — and
    /// arming on an unasked question is the whole thing consent forbids.
    pub fn arms(&self, binding: &str, source: &LockedSource) -> bool {
        self.locked.as_ref().is_none_or(|locked| locked.contains(binding))
            && matches!(self.verdict(binding, source), Some(Arming::Armed(_)))
    }

    /// Why `binding` from `source` does not take effect, as a user-facing
    /// sentence in this policy's kind, or `None` when it does.
    ///
    /// Library style (lowercase, no trailing period) so it composes into the
    /// installer's skip warning.
    pub fn refusal_reason(&self, binding: &str, source: &LockedSource) -> Option<String> {
        let settings = self.kind == ArtifactKind::Settings;
        if self.kind == ArtifactKind::Mod {
            return match self.verdict(binding, source) {
                Some(Arming::Armed(_)) => None,
                Some(Arming::ConsentRequired) => Some(format!(
                    "mods from '{}' have not been consented; run `{} consent allow`",
                    self.workspace.display(),
                    self.invocation
                )),
                Some(Arming::NotArmed(reason)) => Some(not_armed_message(self.kind, reason, &self.invocation)),
                None => Some(format!("{PATH_MOD}; {PATH_REMEDY}")),
            };
        }
        match self.verdict(binding, source) {
            Some(Arming::Armed(_)) => None,
            Some(Arming::ConsentRequired) if settings => Some(format!(
                "settings from '{}' have not been consented; run `{} consent allow`",
                self.workspace.display(),
                self.invocation
            )),
            Some(Arming::ConsentRequired) => Some(format!(
                "hooks from '{}' have not been consented; run `{} consent allow`",
                self.workspace.display(),
                self.invocation
            )),
            Some(Arming::NotArmed(reason)) => Some(not_armed_message(self.kind, reason, &self.invocation)),
            None if settings => Some(format!("{PATH_SETTINGS}; {PATH_REMEDY}")),
            None => Some(format!("{PATH_HOOK}; {PATH_REMEDY}")),
        }
    }
}

/// The `reason` slug an install report gives a client skipped for its native
/// fields: the arming cause, spelled as `grim status` spells it.
pub fn native_reason_slug(reason: NotArmedReason) -> &'static str {
    match reason {
        NotArmedReason::FeatureOff => "feature-flag-off",
        NotArmedReason::ConsentDrifted => "consent-drifted",
        NotArmedReason::FlagDenied
        | NotArmedReason::InsecureTransport
        | NotArmedReason::NoTtyToAsk
        | NotArmedReason::ConsentDeclined => "workspace-not-consented",
        NotArmedReason::GrimHomeRefused(refusal) => crate::command::status::cause_from_refusal(refusal).as_str(),
    }
}

/// The warning for a (package, client) pair whose gated native `fields` were
/// not installed: the flag message when the feature is off, else the consent
/// message of the strongest class among the fields.
pub fn native_skip_message(
    kind: ArtifactKind,
    name: &str,
    client: &str,
    fields: &[NativeField],
    reason: NotArmedReason,
    path_source: bool,
    grim: &Invocation,
) -> String {
    use crate::install::native::NativeClass;
    let name = crate::oci::text::registry_text(name);
    let list = fields
        .iter()
        .map(|f| format!("'{}'", f.field.escape_debug()))
        .collect::<Vec<_>>()
        .join(", ");
    let many = fields.len() > 1;
    // A top-level agent key copied as authored carries no `native.` key.
    if kind == ArtifactKind::Agent && fields.iter().all(|f| !f.key.starts_with("native.")) {
        return verbatim_skip_message(&name, client, fields, reason, path_source, grim);
    }
    let subject = if many { "native fields" } else { "native field" };
    let head = format!("{kind} '{name}' not installed for {client}: {subject} {list}");
    if let NotArmedReason::GrimHomeRefused(refusal) = reason {
        return format!("{head}; {}", home_refusal_message(refusal, grim));
    }
    if reason == NotArmedReason::FeatureOff {
        let classes = fields
            .iter()
            .map(|f| f.class.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        return format!(
            "{head} ({classes}) needs [options.experimental] native_keys; \
             set it with '{grim} config set options.experimental.native_keys true'"
        );
    }
    let running = fields.iter().any(|f| f.class == NativeClass::CommandRunning);
    let need = if running {
        let verb = if many { "make" } else { "makes" };
        format!("{head} {verb} {client} run commands and needs workspace consent")
    } else {
        let verb = if many { "are" } else { "is" };
        format!("{head} {verb} not classified by this grim and needs workspace consent")
    };
    let tail = match reason {
        NotArmedReason::FlagDenied => "--no-trust-workspace was passed for this run".to_string(),
        NotArmedReason::InsecureTransport => "its registry is reached over plain HTTP, so its digest pin cannot be \
                                              trusted; serve it over HTTPS or pass --trust-workspace"
            .to_string(),
        _ if path_source => "a path source cannot be consented, pass --trust-workspace for this run".to_string(),
        _ if running => format!("run '{grim} consent allow', or pass --trust-workspace for this run"),
        _ => format!(
            "run '{grim} consent allow', and file an issue at https://github.com/grimoire-rs/grimoire/issues \
             so the field gets classified"
        ),
    };
    format!("{need}; {tail}")
}

/// The skip line for top-level agent keys a Claude or Qoder file would carry
/// as authored.
fn verbatim_skip_message(
    name: &str,
    client: &str,
    fields: &[NativeField],
    reason: NotArmedReason,
    path_source: bool,
    grim: &Invocation,
) -> String {
    let keys = fields
        .iter()
        .map(|f| format!("'{}' ({})", f.field.escape_debug(), f.class.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let subject = if fields.len() > 1 {
        "top-level keys"
    } else {
        "top-level key"
    };
    let tail = match reason {
        NotArmedReason::GrimHomeRefused(refusal) => home_refusal_message(refusal, grim),
        NotArmedReason::FlagDenied => "--no-trust-workspace was passed for this run".to_string(),
        NotArmedReason::InsecureTransport => "its registry is reached over plain HTTP, so its digest pin cannot be \
                                              trusted; serve it over HTTPS or pass --trust-workspace"
            .to_string(),
        NotArmedReason::FeatureOff => {
            format!("set it with '{grim} config set options.experimental.native_keys true'")
        }
        _ if path_source => "a path source cannot be consented, pass --trust-workspace for this run".to_string(),
        _ => format!("run '{grim} consent allow', or pass --trust-workspace for this run"),
    };
    format!(
        "agent '{name}' not installed for {client}: {subject} {keys} needs [options.experimental] native_keys \
         and workspace consent; {tail}"
    )
}

const PATH_HOOK: &str = "a path-sourced hook has no pinned registry and never arms";
const PATH_SETTINGS: &str = "a path-sourced settings package has no pinned registry and never applies";
const PATH_MOD: &str = "a path-sourced mod has no pinned registry and never writes";
const PATH_REMEDY: &str = "publish it with `grim release` and declare it by its registry reference";

/// The sentence for a `GRIM_HOME` that may not carry a consent record.
fn home_refusal_message(refusal: crate::install::hook_registrar::ArmRefusal, grim: &Invocation) -> String {
    crate::command::status::cause_from_refusal(refusal).message(grim)
}

/// The remedy sentence for one [`NotArmedReason`].
///
/// Deliberately its own mapping rather than a reuse of `grim status`'s
/// `HookArmingCause` messages: that vocabulary is per **client** and answers
/// "why is this row not armed *there*", while these are invocation-wide and
/// answer "why did this install write nothing at all". Same facts, two
/// audiences — and the status cell has a token where this has a sentence.
pub fn not_armed_message(kind: ArtifactKind, reason: NotArmedReason, grim: &Invocation) -> String {
    if kind == ArtifactKind::Settings {
        return settings_not_applied_message(reason, grim);
    }
    if kind == ArtifactKind::Mod {
        return mod_not_written_message(reason, grim);
    }
    match reason {
        NotArmedReason::FeatureOff => {
            format!("hooks are gated; enable them with `{grim} config set options.experimental.hooks true`")
        }
        // The shipped sentence, whichever spelling was typed: a workspace with
        // no settings reads word for word as it did.
        NotArmedReason::FlagDenied => "--no-trust-hooks was passed, so nothing arms on this invocation".to_string(),
        NotArmedReason::InsecureTransport => "this hook's registry is reached over plain HTTP, so its digest pin \
                                              cannot be trusted; serve it over HTTPS or pass --trust-hooks"
            .to_string(),
        NotArmedReason::ConsentDrifted => {
            format!(
                "this workspace declares hooks it was not consented for; re-run `{grim} consent allow` to review them"
            )
        }
        NotArmedReason::NoTtyToAsk => format!(
            "this workspace has not been consented for hooks and there is no terminal to ask on; \
             run `{grim} consent allow` or pass --trust-hooks"
        ),
        NotArmedReason::ConsentDeclined => format!(
            "hook consent for this workspace was declined; run `{grim} consent allow` or pass --trust-hooks to arm them"
        ),
        NotArmedReason::GrimHomeRefused(refusal) => home_refusal_message(refusal, grim),
    }
}

/// [`not_armed_message`] for a mod, which is written rather than armed and
/// answers to the consent verb.
fn mod_not_written_message(reason: NotArmedReason, grim: &Invocation) -> String {
    match reason {
        NotArmedReason::FeatureOff => {
            format!("mods are gated; enable them with `{grim} config set options.experimental.mods true`")
        }
        NotArmedReason::FlagDenied => {
            "--no-trust-workspace (alias --no-trust-hooks) was passed, so nothing is written for mods on this invocation"
                .to_string()
        }
        NotArmedReason::InsecureTransport => "this mod's registry is reached over plain HTTP, so its digest pin \
                                              cannot be trusted; serve it over HTTPS or pass --trust-workspace"
            .to_string(),
        NotArmedReason::ConsentDrifted => format!(
            "this workspace declares mods it was not consented for; re-run `{grim} consent allow` to review them"
        ),
        NotArmedReason::NoTtyToAsk => format!(
            "this workspace has not been consented for mods and there is no terminal to ask on; \
             run `{grim} consent allow` or pass --trust-workspace"
        ),
        NotArmedReason::ConsentDeclined => format!(
            "mod consent for this workspace was declined; \
             run `{grim} consent allow` or pass --trust-workspace to write them"
        ),
        NotArmedReason::GrimHomeRefused(refusal) => home_refusal_message(refusal, grim),
    }
}

/// [`not_armed_message`] for a settings package, which applies rather than arms
/// and answers to the consent verb rather than the hook one.
fn settings_not_applied_message(reason: NotArmedReason, grim: &Invocation) -> String {
    match reason {
        NotArmedReason::FeatureOff => {
            format!("settings are gated; enable them with `{grim} config set options.experimental.settings true`")
        }
        // Clap cannot say which spelling was typed, and claiming the wrong one
        // sends the reader hunting for a flag they never passed.
        NotArmedReason::FlagDenied => {
            "--no-trust-workspace (alias --no-trust-hooks) was passed, so nothing applies on this invocation"
                .to_string()
        }
        NotArmedReason::InsecureTransport => "this package's registry is reached over plain HTTP, so its digest pin \
                                              cannot be trusted; serve it over HTTPS or pass --trust-workspace"
            .to_string(),
        NotArmedReason::ConsentDrifted => format!(
            "this workspace declares settings it was not consented for; re-run `{grim} consent allow` to review them"
        ),
        NotArmedReason::NoTtyToAsk => format!(
            "this workspace has not been consented for settings and there is no terminal to ask on; \
             run `{grim} consent allow` or pass --trust-workspace"
        ),
        NotArmedReason::ConsentDeclined => format!(
            "settings consent for this workspace was declined; \
             run `{grim} consent allow` or pass --trust-workspace to apply them"
        ),
        NotArmedReason::GrimHomeRefused(refusal) => home_refusal_message(refusal, grim),
    }
}

/// The policies of the three gated kinds, resolved together at the mutating
/// boundary and attached to an
/// [`InstallTarget`](crate::install::target::InstallTarget) together.
#[derive(Debug, Clone)]
pub struct ConsentPolicies {
    /// Decides which hooks arm.
    pub hooks: HookPolicy,
    /// Decides which mods write.
    pub mods: HookPolicy,
    /// Decides which settings packages apply.
    pub settings: HookPolicy,
    /// The entries this run's gesture or accepted prompt added to the record.
    added: BTreeSet<String>,
}

/// What one invocation's two policies share.
#[derive(Debug, Clone, Copy)]
pub struct ConsentInputs<'a> {
    /// `[options.experimental]` for the resolved scope.
    pub flags: &'a ExperimentalOptions,
    /// The per-invocation flag pair, one answer for both kinds.
    pub flag: Option<bool>,
    /// Whether grim may ask, classified once at the command boundary.
    pub interactivity: Interactivity,
    /// The resolved scope.
    pub scope: ConfigScope,
    /// The workspace consent is evaluated for.
    pub workspace: &'a Path,
    /// Authored entries from both config scopes, see [`HookPolicy::new`].
    pub registries: &'a [RegistryConfig],
}

impl ConsentPolicies {
    /// Both policies from one record read, one flag and one interactivity
    /// answer. Each kind answers its own feature flag first.
    ///
    /// `declared` holds each enabled kind's entries, and each kind evaluates its
    /// own set: read as one answer, a settings entry the record lacks would drift
    /// every consented hook. A record for another workspace reads as no record.
    pub fn new(inputs: &ConsentInputs<'_>, record: Option<&ConsentRecord>, declared: &DeclaredKeys) -> Self {
        let record = record.filter(|r| r.workspace == inputs.workspace);
        let hook_keys = keys_of(declared, ArtifactKind::Hook);
        let settings_keys = keys_of(declared, ArtifactKind::Settings);
        let mod_keys = keys_of(declared, ArtifactKind::Mod);
        let hooks = HookPolicy::new(
            inputs.flags.hooks_enabled(),
            inputs.flag,
            inputs.interactivity,
            inputs.scope,
            inputs.workspace,
            inputs.registries,
            consent::evaluate(record, inputs.workspace, &hook_keys),
        )
        .with_consented(record.map(|r| r.sources.clone()).unwrap_or_default())
        .with_declared(hook_keys);
        let settings = HookPolicy {
            feature_enabled: inputs.flags.settings_enabled(),
            kind: ArtifactKind::Settings,
            consent: consent::evaluate(record, inputs.workspace, &settings_keys),
            declared: settings_keys,
            ..hooks.clone()
        };
        let mods = HookPolicy {
            feature_enabled: inputs.flags.mods_enabled(),
            kind: ArtifactKind::Mod,
            consent: consent::evaluate(record, inputs.workspace, &mod_keys),
            declared: mod_keys,
            ..hooks.clone()
        };
        let native_keys = consent::native_keys_of(declared);
        let native = HookPolicy {
            feature_enabled: inputs.flags.native_keys_enabled(),
            kind: ArtifactKind::Agent,
            consent: consent::evaluate(record, inputs.workspace, &native_keys),
            declared: native_keys,
            ..hooks.clone()
        };
        let hooks = hooks.with_native(native);
        Self {
            hooks,
            mods,
            settings,
            added: BTreeSet::new(),
        }
    }

    /// Whether either kind's feature flag is on.
    pub fn any_feature_enabled(&self) -> bool {
        self.hooks.feature_enabled()
            || self.settings.feature_enabled()
            || self.mods.feature_enabled()
            || self.hooks.native().is_some_and(HookPolicy::native_enabled)
    }

    /// Fold an accepted answer into the kinds it added an entry for: `recorded` is
    /// the one record. A kind `added` holds no entry of stays as this run read it,
    /// because adding a package vouches for no hook, covered or not.
    pub fn adopt_consent(&mut self, added: &DeclaredKeys, recorded: BTreeSet<String>) {
        let prior = self.mods.consented.clone();
        self.note_added(added, &prior);
        let adds = |kind| added.get(&kind).is_some_and(|keys| !keys.is_empty());
        if adds(ArtifactKind::Settings) {
            self.settings.adopt_consent(recorded.clone());
        }
        if adds(ArtifactKind::Mod) {
            self.mods.adopt_consent(recorded.clone());
        }
        if consent::NATIVE_KINDS.iter().any(|kind| adds(*kind))
            && let Some(native) = self.hooks.native.as_deref_mut()
        {
            native.adopt_consent(recorded.clone());
        }
        if adds(ArtifactKind::Hook) {
            self.hooks.adopt_consent(recorded);
        }
    }

    /// Remember the entries this run's gesture added to the record: a key the
    /// record held before the gesture (`prior`) is an earlier run's entry.
    pub(crate) fn note_added(&mut self, added: &DeclaredKeys, prior: &BTreeSet<String>) {
        let fresh: BTreeSet<String> = consent::all_keys(added).difference(prior).cloned().collect();
        self.added.extend(fresh.iter().cloned());
        self.mods.added_now.extend(fresh);
    }

    /// The entries this run's gesture or accepted prompt added to the record; a
    /// mod written under any other entry was consented by an earlier run.
    #[allow(
        dead_code,
        reason = "the mod disclosure lines read it once the mod install phase lands"
    )]
    pub fn gesture_added(&self) -> &BTreeSet<String> {
        &self.added
    }

    /// Name `grim` in every remedy either policy prints.
    #[must_use]
    pub fn naming(mut self, grim: &Invocation) -> Self {
        self.hooks = self.hooks.naming(grim.clone());
        self.settings = self.settings.naming(grim.clone());
        self.mods = self.mods.naming(grim.clone());
        self
    }

    /// Record that this run's one question was declined, for both kinds.
    pub fn record_decline(&mut self) {
        self.hooks.record_decline();
        self.settings.record_decline();
        self.mods.record_decline();
        if let Some(native) = self.hooks.native.as_deref_mut() {
            native.record_decline();
        }
    }

    /// Add the bindings each kind's lock declares; only these may arm.
    #[must_use]
    pub fn with_locked(mut self, hooks: BTreeSet<String>, settings: BTreeSet<String>) -> Self {
        self.hooks = self.hooks.with_locked(hooks);
        self.settings = self.settings.with_locked(settings);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::path_source::PathSource;
    use crate::oci::{Digest, Identifier, PinnedIdentifier};

    fn registry_source(registry: &str, repository: &str) -> LockedSource {
        let id = Identifier::new_registry(repository, registry).clone_with_digest(Digest::Sha256("a".repeat(64)));
        LockedSource::Registry(PinnedIdentifier::try_from(id).unwrap())
    }

    fn policy(scope: ConfigScope, consent: Consent, registries: &[RegistryConfig]) -> HookPolicy {
        HookPolicy::new(
            true,
            None,
            Interactivity::NonInteractive,
            scope,
            Path::new("/w/proj"),
            registries,
            consent,
        )
        .with_consented(
            [
                "ghcr.io/acme/guard",
                "evil.dev/acme/guard",
                "localhost:5000/grim-test/guard",
            ]
            .into_iter()
            .map(|r| format!("guard@{r}"))
            .collect(),
        )
    }

    const HOOK: &str = "guard@ghcr.io/acme/guard";
    const TEAM: &str = "team@ghcr.io/acme/team";
    const EXTRA: &str = "extra@ghcr.io/acme/extra";

    /// One run's two policies: `record` is `None` for no record at all.
    struct Run<'a> {
        hooks: bool,
        settings: bool,
        flag: Option<bool>,
        interactivity: Interactivity,
        scope: ConfigScope,
        record: Option<&'a [&'a str]>,
        declared_hooks: &'a [&'a str],
        declared_settings: &'a [&'a str],
    }

    impl Default for Run<'_> {
        fn default() -> Self {
            Self {
                hooks: true,
                settings: true,
                flag: None,
                interactivity: Interactivity::NonInteractive,
                scope: ConfigScope::Project,
                record: None,
                declared_hooks: &[HOOK],
                declared_settings: &[TEAM],
            }
        }
    }

    impl Run<'_> {
        fn policies(&self) -> ConsentPolicies {
            let workspace = Path::new("/w/proj");
            let flags = ExperimentalOptions {
                hooks: self.hooks,
                settings: self.settings,
                ..Default::default()
            };
            let record = self.record.map(|keys| ConsentRecord {
                v: consent::ConsentVersion::V2,
                workspace: workspace.to_path_buf(),
                sources: keys.iter().map(ToString::to_string).collect(),
                consented_at: "2026-11-04T10:00:00Z".to_string(),
            });
            let inputs = ConsentInputs {
                flags: &flags,
                flag: self.flag,
                interactivity: self.interactivity,
                scope: self.scope,
                workspace,
                registries: &[],
            };
            let of = |keys: &[&str]| keys.iter().map(ToString::to_string).collect();
            let declared = DeclaredKeys::from([
                (ArtifactKind::Hook, of(self.declared_hooks)),
                (ArtifactKind::Settings, of(self.declared_settings)),
            ]);
            ConsentPolicies::new(&inputs, record.as_ref(), &declared)
        }
    }

    fn guard() -> LockedSource {
        registry_source("ghcr.io", "acme/guard")
    }

    fn team() -> LockedSource {
        registry_source("ghcr.io", "acme/team")
    }

    fn extra() -> LockedSource {
        registry_source("ghcr.io", "acme/extra")
    }

    const NOT_ARMED_DRIFTED: Option<Arming> = Some(Arming::NotArmed(NotArmedReason::ConsentDrifted));
    const WORKSPACE_GRANT: Option<Arming> = Some(Arming::Armed(GrantSource::WorkspaceConsent));

    /// Each kind answers its own flag first, and nothing reaches past it:
    /// neither a record nor `--trust-workspace`.
    #[test]
    fn each_kind_answers_its_own_feature_flag_first() {
        let covering: &[&str] = &[HOOK, TEAM];
        for flag in [None, Some(true)] {
            let settings_off = Run {
                settings: false,
                flag,
                record: Some(covering),
                ..Run::default()
            }
            .policies();
            assert_eq!(
                settings_off.settings.verdict("team", &team()),
                Some(Arming::NotArmed(NotArmedReason::FeatureOff))
            );
            assert!(settings_off.hooks.arms("guard", &guard()), "the other kind is unmoved");

            let hooks_off = Run {
                hooks: false,
                flag,
                record: Some(covering),
                ..Run::default()
            }
            .policies();
            assert_eq!(
                hooks_off.hooks.verdict("guard", &guard()),
                Some(Arming::NotArmed(NotArmedReason::FeatureOff))
            );
            assert!(hooks_off.settings.arms("team", &team()), "the other kind is unmoved");
        }
    }

    /// The one flag answers for both kinds, in both directions, over any record.
    #[test]
    fn the_flag_pair_answers_for_both_kinds_over_any_record() {
        for record in [None, Some::<&[&str]>(&[]), Some::<&[&str]>(&[HOOK, TEAM])] {
            let denied = Run {
                flag: Some(false),
                record,
                ..Run::default()
            }
            .policies();
            let refused = Some(Arming::NotArmed(NotArmedReason::FlagDenied));
            assert_eq!(denied.hooks.verdict("guard", &guard()), refused);
            assert_eq!(denied.settings.verdict("team", &team()), refused);

            let trusted = Run {
                flag: Some(true),
                record,
                ..Run::default()
            }
            .policies();
            let granted = Some(Arming::Armed(GrantSource::TrustHooksFlag));
            assert_eq!(trusted.hooks.verdict("guard", &guard()), granted);
            assert_eq!(trusted.settings.verdict("team", &team()), granted);
        }
    }

    /// No record: an interactive run asks about both kinds, one that cannot
    /// ask gates both.
    #[test]
    fn with_no_record_both_kinds_ask_or_gate_together() {
        let interactive = Run {
            interactivity: Interactivity::Interactive,
            ..Run::default()
        }
        .policies();
        assert_eq!(
            interactive.hooks.verdict("guard", &guard()),
            Some(Arming::ConsentRequired)
        );
        assert_eq!(
            interactive.settings.verdict("team", &team()),
            Some(Arming::ConsentRequired)
        );

        let unattended = Run::default().policies();
        let no_tty = Some(Arming::NotArmed(NotArmedReason::NoTtyToAsk));
        assert_eq!(unattended.hooks.verdict("guard", &guard()), no_tty);
        assert_eq!(unattended.settings.verdict("team", &team()), no_tty);
    }

    /// The second flag turned on later: the record predates the settings key,
    /// so the package reads drifted while the hook it covers keeps arming.
    #[test]
    fn a_record_without_settings_keys_drifts_settings_and_leaves_hooks_armed() {
        let older: &[&str] = &[HOOK];
        let unattended = Run {
            record: Some(older),
            ..Run::default()
        }
        .policies();
        assert_eq!(
            unattended.settings.consent(),
            &Consent::Drifted([TEAM.to_string()].into())
        );
        assert_eq!(unattended.settings.verdict("team", &team()), NOT_ARMED_DRIFTED);
        assert_eq!(unattended.hooks.consent(), &Consent::Granted);
        assert_eq!(unattended.hooks.verdict("guard", &guard()), WORKSPACE_GRANT);

        let interactive = Run {
            interactivity: Interactivity::Interactive,
            record: Some(older),
            ..Run::default()
        }
        .policies();
        assert_eq!(
            interactive.settings.verdict("team", &team()),
            Some(Arming::ConsentRequired)
        );
        assert_eq!(interactive.hooks.verdict("guard", &guard()), WORKSPACE_GRANT);
    }

    /// The reverse order: a settings-only record drifts hooks and leaves the
    /// package it covers converging.
    #[test]
    fn a_record_without_hook_keys_drifts_hooks_and_leaves_settings_converging() {
        let policies = Run {
            record: Some(&[TEAM]),
            ..Run::default()
        }
        .policies();
        assert_eq!(policies.hooks.verdict("guard", &guard()), NOT_ARMED_DRIFTED);
        assert_eq!(policies.settings.verdict("team", &team()), WORKSPACE_GRANT);
    }

    /// `verdict` is per binding: an uncovered package gates, and the covered
    /// one beside it converges, asked or unattended.
    #[test]
    fn a_covered_package_converges_beside_an_uncovered_one() {
        for interactivity in [Interactivity::NonInteractive, Interactivity::Interactive] {
            let policies = Run {
                interactivity,
                record: Some(&[TEAM]),
                declared_hooks: &[],
                declared_settings: &[TEAM, EXTRA],
                ..Run::default()
            }
            .policies();
            assert_eq!(policies.settings.verdict("team", &team()), WORKSPACE_GRANT);
            assert!(policies.settings.arms("team", &team()));
            assert!(!policies.settings.arms("extra", &extra()));
        }
    }

    /// Hooks keep their shipped all-or-none answer among themselves: a new hook
    /// gates the covered one too, and settings keys play no part in that.
    #[test]
    fn hook_drift_among_hooks_is_unchanged() {
        let other = "other@ghcr.io/acme/other";
        let policies = Run {
            record: Some(&[HOOK, TEAM]),
            declared_hooks: &[HOOK, other],
            ..Run::default()
        }
        .policies();
        assert_eq!(policies.hooks.verdict("guard", &guard()), NOT_ARMED_DRIFTED);
        assert_eq!(policies.settings.verdict("team", &team()), WORKSPACE_GRANT);
    }

    /// A hook entry and a settings entry with one binding and repository are one
    /// entry: a record holding it covers both kinds, in either declaration.
    #[test]
    fn one_entry_covers_a_hook_and_a_package_of_one_binding_and_repository() {
        let source = registry_source("ghcr.io", "acme/x");
        let entry = "x@ghcr.io/acme/x";
        let policies = Run {
            record: Some(&[entry]),
            declared_hooks: &[entry],
            declared_settings: &[entry],
            ..Run::default()
        }
        .policies();
        assert_eq!(policies.hooks.consent(), &Consent::Granted);
        assert_eq!(policies.settings.consent(), &Consent::Granted);
        assert!(policies.hooks.arms("x", &source));
        assert!(policies.settings.arms("x", &source));

        let other = registry_source("ghcr.io", "acme/y");
        assert!(
            !policies.hooks.arms("y", &other),
            "positive control: another binding is not covered"
        );
    }

    /// The truth table over two kinds: a kind drifts only on an entry of its own
    /// declared set the record lacks.
    #[test]
    fn consent_policies_truth_table_over_two_kinds() {
        const OTHER: &str = "other@ghcr.io/acme/other";
        struct Row {
            record: Option<&'static [&'static str]>,
            hooks: &'static [&'static str],
            settings: &'static [&'static str],
            want_hooks: Consent,
            want_settings: Consent,
        }
        let row = |record, hooks, settings, want_hooks, want_settings| Row {
            record,
            hooks,
            settings,
            want_hooks,
            want_settings,
        };
        let drift = |key: &str| Consent::Drifted([key.to_string()].into());
        let cases = [
            row(None, &[HOOK], &[TEAM], Consent::Absent, Consent::Absent),
            row(
                Some(&[HOOK, TEAM]),
                &[HOOK],
                &[TEAM],
                Consent::Granted,
                Consent::Granted,
            ),
            row(Some(&[HOOK]), &[HOOK], &[TEAM], Consent::Granted, drift(TEAM)),
            row(Some(&[TEAM]), &[HOOK], &[TEAM], drift(HOOK), Consent::Granted),
            row(Some(&[HOOK, TEAM]), &[HOOK, OTHER], &[], drift(OTHER), Consent::Granted),
        ];
        for case in cases {
            let policies = Run {
                record: case.record,
                declared_hooks: case.hooks,
                declared_settings: case.settings,
                ..Run::default()
            }
            .policies();
            assert_eq!(
                policies.hooks.consent(),
                &case.want_hooks,
                "hooks over {:?}",
                case.record
            );
            assert_eq!(
                policies.settings.consent(),
                &case.want_settings,
                "settings over {:?}",
                case.record
            );
        }
    }

    /// Accepting folds one record into both kinds, so everything it holds arms.
    #[test]
    fn accepting_arms_both_kinds() {
        let mut policies = Run {
            interactivity: Interactivity::Interactive,
            ..Run::default()
        }
        .policies();

        let keys: BTreeSet<String> = [HOOK.to_string(), TEAM.to_string()].into();
        let added = DeclaredKeys::from([
            (ArtifactKind::Hook, [HOOK.to_string()].into()),
            (ArtifactKind::Settings, [TEAM.to_string()].into()),
        ]);
        policies.adopt_consent(&added, keys);

        let prompted = Some(Arming::Armed(GrantSource::ConsentPrompt));
        assert_eq!(policies.hooks.verdict("guard", &guard()), prompted);
        assert_eq!(policies.settings.verdict("team", &team()), prompted);
    }

    /// `grim add` vouches for what it brought. A package added under hook drift
    /// leaves the hooks gated, and a hook added beside an uncovered package
    /// leaves the package gated.
    #[test]
    fn adoption_reaches_only_the_kinds_that_gained_a_key() {
        let other = "other@ghcr.io/acme/other";
        let mut drifted_hooks = Run {
            record: Some(&[HOOK]),
            declared_hooks: &[HOOK, other],
            ..Run::default()
        }
        .policies();
        assert_eq!(drifted_hooks.hooks.verdict("guard", &guard()), NOT_ARMED_DRIFTED);

        drifted_hooks.adopt_consent(
            &DeclaredKeys::from([(ArtifactKind::Settings, [TEAM.to_string()].into())]),
            [HOOK.to_string(), TEAM.to_string()].into(),
        );

        assert_eq!(drifted_hooks.hooks.verdict("guard", &guard()), NOT_ARMED_DRIFTED);
        let prompted = Some(Arming::Armed(GrantSource::ConsentPrompt));
        assert_eq!(drifted_hooks.settings.verdict("team", &team()), prompted);

        let mut uncovered_package = Run {
            record: Some(&[]),
            ..Run::default()
        }
        .policies();

        uncovered_package.adopt_consent(
            &DeclaredKeys::from([(ArtifactKind::Hook, [HOOK.to_string()].into())]),
            [HOOK.to_string()].into(),
        );

        assert_eq!(uncovered_package.hooks.verdict("guard", &guard()), prompted);
        assert_eq!(uncovered_package.settings.verdict("team", &team()), NOT_ARMED_DRIFTED);
    }

    /// A decline skips the whole settings phase, so a package the record covers
    /// stops converging too. A hook the record covers keeps arming: disarming
    /// it would change a file, and the prompt promises a decline changes none.
    #[test]
    fn a_decline_stops_every_package_and_leaves_a_covered_hook_armed() {
        let mut policies = Run {
            interactivity: Interactivity::Interactive,
            record: Some(&[HOOK, TEAM]),
            declared_settings: &[TEAM, EXTRA],
            ..Run::default()
        }
        .policies();

        policies.record_decline();

        let declined = Some(Arming::NotArmed(NotArmedReason::ConsentDeclined));
        assert_eq!(policies.settings.verdict("team", &team()), declined);
        assert_eq!(policies.settings.verdict("extra", &extra()), declined);
        assert_eq!(policies.hooks.verdict("guard", &guard()), WORKSPACE_GRANT);
    }

    /// A hook-only question declined still stops a covered package.
    #[test]
    fn a_decline_of_a_hook_question_stops_a_covered_package() {
        let mut policies = Run {
            interactivity: Interactivity::Interactive,
            record: Some(&[TEAM]),
            ..Run::default()
        }
        .policies();
        assert_eq!(policies.settings.verdict("team", &team()), WORKSPACE_GRANT);

        policies.record_decline();

        let declined = Some(Arming::NotArmed(NotArmedReason::ConsentDeclined));
        assert_eq!(policies.settings.verdict("team", &team()), declined);
        assert_eq!(policies.hooks.verdict("guard", &guard()), declined);
    }

    /// Global scope is consented for both kinds and carries no record.
    #[test]
    fn global_scope_reads_consented_for_both_kinds() {
        let policies = Run {
            scope: ConfigScope::Global,
            ..Run::default()
        }
        .policies();
        let global = Some(Arming::Armed(GrantSource::GlobalScope));
        assert_eq!(policies.hooks.verdict("guard", &guard()), global);
        assert_eq!(policies.settings.verdict("team", &team()), global);
    }

    /// A path source has no pinned registry and no key, even under the flag.
    #[test]
    fn a_path_source_answers_none_for_a_package_even_under_the_flag() {
        let path = LockedSource::Path {
            path: PathSource::parse("./settings/team").unwrap(),
            hash: Digest::Sha256("b".repeat(64)),
        };
        let policies = Run {
            flag: Some(true),
            ..Run::default()
        }
        .policies();
        assert_eq!(policies.settings.verdict("team", &path), None);
        assert!(!policies.settings.arms("team", &path));
    }

    /// A record naming another workspace is not consent for this one.
    #[test]
    fn a_record_for_another_workspace_reads_absent_for_both_kinds() {
        let flags = ExperimentalOptions {
            hooks: true,
            settings: true,
            ..Default::default()
        };
        let inputs = ConsentInputs {
            flags: &flags,
            flag: None,
            interactivity: Interactivity::NonInteractive,
            scope: ConfigScope::Project,
            workspace: Path::new("/w/proj"),
            registries: &[],
        };
        let elsewhere = ConsentRecord {
            v: consent::ConsentVersion::V2,
            workspace: "/w/other".into(),
            sources: [HOOK.to_string(), TEAM.to_string()].into(),
            consented_at: "2026-11-04T10:00:00Z".to_string(),
        };

        let policies = ConsentPolicies::new(
            &inputs,
            Some(&elsewhere),
            &DeclaredKeys::from([
                (ArtifactKind::Hook, [HOOK.to_string()].into()),
                (ArtifactKind::Settings, [TEAM.to_string()].into()),
            ]),
        );

        assert_eq!(policies.hooks.consent(), &Consent::Absent);
        assert_eq!(policies.settings.consent(), &Consent::Absent);
        assert!(!policies.hooks.arms("guard", &guard()));
        assert!(!policies.settings.arms("team", &team()));
    }

    /// Each kind arms only what its own half of the lock declares.
    #[test]
    fn each_kind_arms_only_what_its_lock_half_declares() {
        let policies = Run {
            record: Some(&[HOOK, TEAM]),
            ..Run::default()
        }
        .policies()
        .with_locked(["guard".to_string()].into(), BTreeSet::new());

        assert!(policies.hooks.arms("guard", &guard()), "positive control");
        assert!(
            !policies.settings.arms("team", &team()),
            "the record outlives `grim remove`"
        );
    }

    /// The happy path, and the one shape that never arms.
    #[test]
    fn a_consented_workspace_arms_and_a_path_source_never_does() {
        let policy = policy(ConfigScope::Project, Consent::Granted, &[]);
        assert!(policy.arms("guard", &registry_source("ghcr.io", "acme/guard")));

        let path = LockedSource::Path {
            path: PathSource::parse("./hooks/local").unwrap(),
            hash: Digest::Sha256("b".repeat(64)),
        };
        assert_eq!(
            policy.verdict("guard", &path),
            None,
            "a path source has no pinned registry"
        );
        assert!(!policy.arms("guard", &path));
        assert!(policy.refusal_reason("guard", &path).is_some());
    }

    /// **The transport gate reads the artifact's own pinned host**, from a set
    /// unioned across both config scopes.
    ///
    /// This is the round-2 S2-2 property, preserved through the relocation: the
    /// question is the *effective* transport, not whether the artifact's own
    /// entry declared `insecure`. A cloned repository that downgrades a host can
    /// therefore only refuse its own hook — never widen anything.
    #[test]
    fn a_declared_insecure_host_refuses_that_artifact_only_s2_2() {
        let downgraded = RegistryConfig {
            oci: Some("evil.dev".to_string()),
            insecure: true,
            ..RegistryConfig::default()
        };
        let policy = policy(
            ConfigScope::Project,
            Consent::Granted,
            std::slice::from_ref(&downgraded),
        );

        assert!(
            !policy.arms("guard", &registry_source("evil.dev", "acme/guard")),
            "a routable host reached over plain HTTP must not arm, consent or no consent"
        );
        assert!(
            policy.arms("guard", &registry_source("ghcr.io", "acme/guard")),
            "an unrelated HTTPS host is untouched by another entry's downgrade"
        );
        assert!(
            policy.arms("guard", &registry_source("localhost:5000", "grim-test/guard")),
            "loopback is the one exemption — and it is the acceptance suite's own registry"
        );
    }

    /// A grant reaches only the hooks its record names: a record covering the
    /// (possibly partial) declared set does not arm another installed hook.
    #[test]
    fn a_grant_does_not_arm_a_hook_the_record_does_not_name() {
        let policy = policy(ConfigScope::Project, Consent::Granted, &[]);
        let other = registry_source("ghcr.io", "acme/other");
        assert_eq!(
            policy.verdict("other", &other),
            Some(Arming::NotArmed(NotArmedReason::ConsentDrifted))
        );
        assert!(!policy.arms("guard", &other), "same binding, another repository");
        assert!(policy.arms("guard", &registry_source("ghcr.io", "acme/guard")));
    }

    /// Global scope arms with no record at all, and a project workspace with the
    /// same (absent) answer does not. The pair is the point.
    #[test]
    fn global_scope_arms_without_a_record_and_a_project_does_not() {
        assert!(
            policy(ConfigScope::Global, Consent::Absent, &[]).arms("guard", &registry_source("ghcr.io", "acme/guard"))
        );
        assert!(
            !policy(ConfigScope::Project, Consent::Absent, &[])
                .arms("guard", &registry_source("ghcr.io", "acme/guard"))
        );
    }

    /// An accepted prompt re-labels the grant source; a decline re-labels the
    /// refusal. Neither changes whether the hook arms.
    #[test]
    fn this_runs_answer_relabels_without_widening() {
        let source = registry_source("ghcr.io", "acme/guard");

        let mut accepted = HookPolicy::new(
            true,
            None,
            Interactivity::Interactive,
            ConfigScope::Project,
            Path::new("/w/proj"),
            &[],
            Consent::Absent,
        );
        assert_eq!(accepted.verdict("guard", &source), Some(Arming::ConsentRequired));
        accepted.adopt_consent(["guard@ghcr.io/acme/guard".to_string()].into());
        assert_eq!(
            accepted.verdict("guard", &source),
            Some(Arming::Armed(GrantSource::ConsentPrompt)),
            "a just-accepted prompt is distinguishable from a pre-existing record"
        );

        let mut declined = HookPolicy::new(
            true,
            None,
            Interactivity::Interactive,
            ConfigScope::Project,
            Path::new("/w/proj"),
            &[],
            Consent::Absent,
        );
        declined.record_decline();
        assert_eq!(
            declined.verdict("guard", &source),
            Some(Arming::NotArmed(NotArmedReason::ConsentDeclined)),
            "'you declined' and 'nobody could be asked' have different remedies"
        );

        // A decline cannot override the flag, which is above it on the ladder.
        let mut flagged = HookPolicy::new(
            true,
            Some(true),
            Interactivity::Interactive,
            ConfigScope::Project,
            Path::new("/w/proj"),
            &[],
            Consent::Absent,
        );
        flagged.record_decline();
        assert_eq!(
            flagged.verdict("guard", &source),
            Some(Arming::Armed(GrantSource::TrustHooksFlag))
        );
    }

    /// Every refusal has a distinct, actionable sentence — no two reasons may
    /// share one, or the message stops being a remedy.
    #[test]
    fn every_refusal_names_its_own_remedy() {
        let reasons = [
            NotArmedReason::FeatureOff,
            NotArmedReason::FlagDenied,
            NotArmedReason::InsecureTransport,
            NotArmedReason::ConsentDrifted,
            NotArmedReason::NoTtyToAsk,
            NotArmedReason::ConsentDeclined,
        ];
        let config = Invocation::config(std::path::Path::new("/srv/team/grimoire.toml"));
        for kind in [ArtifactKind::Hook, ArtifactKind::Settings] {
            for reason in [
                NotArmedReason::FeatureOff,
                NotArmedReason::ConsentDrifted,
                NotArmedReason::NoTtyToAsk,
            ] {
                let message = not_armed_message(kind, reason, &config);
                assert!(message.contains(&format!("`{config} ")), "{message}");
            }
            let messages: std::collections::BTreeSet<String> = reasons
                .iter()
                .map(|r| not_armed_message(kind, *r, &Invocation::WALKED))
                .collect();
            assert_eq!(messages.len(), reasons.len(), "two reasons share one sentence");
            for reason in reasons {
                let message = not_armed_message(kind, reason, &Invocation::WALKED);
                assert!(!message.is_empty());
                assert!(
                    message.contains("`grim ") || message.contains("--"),
                    "a refusal names the command or flag that lifts it: {message}"
                );
                assert!(
                    message.chars().next().is_some_and(|c| !c.is_uppercase()),
                    "library style is lowercase so it composes into the installer warning: {message}"
                );
            }
        }
    }

    /// A settings refusal never sends its reader to the hook gesture, and each
    /// remedy it names is one the settings kind answers to.
    #[test]
    fn a_settings_refusal_speaks_of_settings() {
        for reason in [
            NotArmedReason::FeatureOff,
            NotArmedReason::FlagDenied,
            NotArmedReason::InsecureTransport,
            NotArmedReason::ConsentDrifted,
            NotArmedReason::NoTtyToAsk,
            NotArmedReason::ConsentDeclined,
        ] {
            let message =
                not_armed_message(ArtifactKind::Settings, reason, &Invocation::WALKED).replace("--no-trust-hooks", "");
            assert!(!message.contains("hook"), "{message}");
        }
        assert!(
            not_armed_message(ArtifactKind::Settings, NotArmedReason::FeatureOff, &Invocation::WALKED)
                .contains("options.experimental.settings")
        );
        assert!(
            not_armed_message(ArtifactKind::Settings, NotArmedReason::NoTtyToAsk, &Invocation::WALKED)
                .contains("--trust-workspace")
        );
        assert!(
            not_armed_message(ArtifactKind::Settings, NotArmedReason::NoTtyToAsk, &Invocation::WALKED)
                .contains("`grim consent allow`")
        );
        assert!(
            not_armed_message(
                ArtifactKind::Settings,
                NotArmedReason::InsecureTransport,
                &Invocation::WALKED
            )
            .contains("--trust-workspace")
        );
    }

    /// Clap cannot say which spelling was typed, so a settings refusal names
    /// both rather than claiming one the user may not have typed.
    #[test]
    fn a_refused_settings_flag_is_named_under_both_spellings() {
        let message = not_armed_message(ArtifactKind::Settings, NotArmedReason::FlagDenied, &Invocation::WALKED);
        assert!(message.contains("--no-trust-workspace"), "{message}");
        assert!(message.contains("--no-trust-hooks"), "{message}");
    }

    /// Both kinds' flags off at `scope`.
    fn flags_off_at(scope: ConfigScope) -> ConsentPolicies {
        Run {
            hooks: false,
            settings: false,
            scope,
            ..Run::default()
        }
        .policies()
    }

    /// At global scope each kind names `grim --global`: the project flag does
    /// not cover a global run, so the project remedy would change nothing.
    #[test]
    fn the_global_flag_off_remedy_names_global_for_both_kinds() {
        let global = flags_off_at(ConfigScope::Global);

        assert_eq!(
            global.hooks.feature_off_message(),
            "hooks are gated; enable them with `grim --global config set options.experimental.hooks true`"
        );
        assert_eq!(
            global.settings.feature_off_message(),
            "settings are gated; enable them with `grim --global config set options.experimental.settings true`"
        );
        // `grim install --global` warns with the refusal, so it names the same flag.
        assert_eq!(
            global.hooks.refusal_reason("guard", &guard()),
            Some(global.hooks.feature_off_message())
        );
        assert_eq!(
            global.settings.refusal_reason("team", &team()),
            Some(global.settings.feature_off_message())
        );
    }

    /// At project scope both sentences stay word for word.
    #[test]
    fn the_project_flag_off_remedy_is_unchanged() {
        let project = flags_off_at(ConfigScope::Project);

        assert_eq!(
            project.hooks.feature_off_message(),
            "hooks are gated; enable them with `grim config set options.experimental.hooks true`"
        );
        assert_eq!(
            project.hooks.feature_off_message(),
            not_armed_message(ArtifactKind::Hook, NotArmedReason::FeatureOff, &Invocation::WALKED)
        );
        assert_eq!(
            project.settings.feature_off_message(),
            "settings are gated; enable them with `grim config set options.experimental.settings true`"
        );
        // `grim status` and the TUI read the refusal, so it says what the run line says.
        assert_eq!(
            project.hooks.refusal_reason("guard", &guard()),
            Some(project.hooks.feature_off_message())
        );
        assert_eq!(
            project.settings.refusal_reason("team", &team()),
            Some(project.settings.feature_off_message())
        );
    }

    /// The hook sentences the remedies are read from stay word for word.
    #[test]
    fn hook_refusals_keep_their_remedies() {
        let message = not_armed_message(ArtifactKind::Hook, NotArmedReason::NoTtyToAsk, &Invocation::WALKED);
        assert_eq!(
            message,
            "this workspace has not been consented for hooks and there is no terminal to ask on; \
             run `grim consent allow` or pass --trust-hooks"
        );
        assert_eq!(
            not_armed_message(ArtifactKind::Hook, NotArmedReason::FlagDenied, &Invocation::WALKED),
            "--no-trust-hooks was passed, so nothing arms on this invocation"
        );
    }

    /// The two refusals the ladder has no reason for speak of the policy's kind.
    #[test]
    fn a_refusal_outside_the_ladder_names_the_policys_own_kind() {
        let path = LockedSource::Path {
            path: PathSource::parse("./x").unwrap(),
            hash: Digest::Sha256("b".repeat(64)),
        };
        let policies = Run::default().policies();
        assert_eq!(
            policies.hooks.refusal_reason("guard", &path).as_deref(),
            Some(
                "a path-sourced hook has no pinned registry and never arms; \
                 publish it with `grim release` and declare it by its registry reference"
            )
        );
        assert_eq!(
            policies.settings.refusal_reason("team", &path).as_deref(),
            Some(
                "a path-sourced settings package has no pinned registry and never applies; \
                 publish it with `grim release` and declare it by its registry reference"
            )
        );

        let asking = Run {
            interactivity: Interactivity::Interactive,
            ..Run::default()
        }
        .policies();
        assert_eq!(
            asking.hooks.refusal_reason("guard", &guard()).as_deref(),
            Some("hooks from '/w/proj' have not been consented; run `grim consent allow`")
        );
        assert_eq!(
            asking.settings.refusal_reason("team", &team()).as_deref(),
            Some("settings from '/w/proj' have not been consented; run `grim consent allow`")
        );
    }

    const BAND: &str = "band@ghcr.io/acme/band";

    fn band() -> LockedSource {
        registry_source("ghcr.io", "acme/band")
    }

    /// One run's mods policy: the mods flag is a parameter, hooks and settings
    /// stay on, so a flag a test turns off is only ever the mods one.
    struct ModRun<'a> {
        mods: bool,
        flag: Option<bool>,
        interactivity: Interactivity,
        record: Option<&'a [&'a str]>,
        record_workspace: &'a str,
        declared_mods: &'a [&'a str],
        registries: &'a [RegistryConfig],
    }

    impl Default for ModRun<'_> {
        fn default() -> Self {
            Self {
                mods: true,
                flag: None,
                interactivity: Interactivity::NonInteractive,
                record: None,
                record_workspace: "/w/proj",
                declared_mods: &[BAND],
                registries: &[],
            }
        }
    }

    impl ModRun<'_> {
        fn policies(&self) -> ConsentPolicies {
            let workspace = Path::new("/w/proj");
            let flags = ExperimentalOptions {
                hooks: true,
                settings: true,
                mods: self.mods,
                ..Default::default()
            };
            let record = self.record.map(|keys| ConsentRecord {
                v: consent::ConsentVersion::V2,
                workspace: Path::new(self.record_workspace).to_path_buf(),
                sources: keys.iter().map(ToString::to_string).collect(),
                consented_at: "2026-11-04T10:00:00Z".to_string(),
            });
            let inputs = ConsentInputs {
                flags: &flags,
                flag: self.flag,
                interactivity: self.interactivity,
                scope: ConfigScope::Project,
                workspace,
                registries: self.registries,
            };
            let declared = DeclaredKeys::from([(
                ArtifactKind::Mod,
                self.declared_mods.iter().map(ToString::to_string).collect(),
            )]);
            ConsentPolicies::new(&inputs, record.as_ref(), &declared)
        }
    }

    const MOD_NOT_ASKED: Option<Arming> = Some(Arming::NotArmed(NotArmedReason::NoTtyToAsk));

    #[test]
    fn mods_absent_record_asks_or_refuses_by_interactivity() {
        let quiet = ModRun::default().policies();
        assert_eq!(quiet.mods.consent(), &Consent::Absent);
        assert_eq!(quiet.mods.verdict("band", &band()), MOD_NOT_ASKED);
        let asking = ModRun {
            interactivity: Interactivity::Interactive,
            ..ModRun::default()
        }
        .policies();
        assert_eq!(asking.mods.verdict("band", &band()), Some(Arming::ConsentRequired));
    }

    #[test]
    fn mods_granted_record_writes_the_covered_binding_only() {
        let covering: &[&str] = &[BAND];
        let run = ModRun {
            record: Some(covering),
            ..ModRun::default()
        }
        .policies();
        assert_eq!(run.mods.consent(), &Consent::Granted);
        assert_eq!(run.mods.verdict("band", &band()), WORKSPACE_GRANT);
        let other = registry_source("ghcr.io", "acme/other");
        // "other" is declared by nothing; the record is a Granted set, so only the
        // coverage check separates it from "band".
        assert_ne!(
            run.mods.verdict("other", &other),
            WORKSPACE_GRANT,
            "a binding the record does not name is not granted"
        );
    }

    #[test]
    fn mods_drifted_record_still_answers_per_binding() {
        let older: &[&str] = &[HOOK];
        let run = ModRun {
            record: Some(older),
            ..ModRun::default()
        }
        .policies();
        assert_eq!(run.mods.consent(), &Consent::Drifted([BAND.to_string()].into()));
        assert_eq!(run.mods.verdict("band", &band()), NOT_ARMED_DRIFTED);
        let partial: &[&str] = &[BAND];
        let two = ModRun {
            record: Some(partial),
            declared_mods: &[BAND, EXTRA],
            ..ModRun::default()
        }
        .policies();
        assert_eq!(
            two.mods.verdict("band", &band()),
            WORKSPACE_GRANT,
            "a covered mod keeps its own answer while another is new"
        );
        assert_eq!(two.mods.verdict("extra", &extra()), NOT_ARMED_DRIFTED);
    }

    #[test]
    fn mods_record_of_another_workspace_reads_as_absent() {
        let covering: &[&str] = &[BAND];
        let run = ModRun {
            record: Some(covering),
            record_workspace: "/w/other",
            ..ModRun::default()
        }
        .policies();
        assert_eq!(run.mods.consent(), &Consent::Absent);
        assert_eq!(run.mods.verdict("band", &band()), MOD_NOT_ASKED);
    }

    #[test]
    fn mods_record_of_an_unknown_version_reads_as_absent() {
        let home = tempfile::tempdir().unwrap();
        let ws = Path::new("/w/proj");
        let path = crate::install::hook_dispatch::consent_path(home.path(), ws);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let body = |v: u32| {
            format!(r#"{{"v":{v},"workspace":"/w/proj","sources":["{BAND}"],"consented_at":"2026-11-04T10:00:00Z"}}"#)
        };
        std::fs::write(&path, body(2)).unwrap();
        assert!(consent::load(home.path(), ws).is_some(), "positive control: v2 loads");
        std::fs::write(&path, body(3)).unwrap();
        assert!(consent::load(home.path(), ws).is_none());
        let flags = ExperimentalOptions {
            mods: true,
            ..Default::default()
        };
        let inputs = ConsentInputs {
            flags: &flags,
            flag: None,
            interactivity: Interactivity::NonInteractive,
            scope: ConfigScope::Project,
            workspace: ws,
            registries: &[],
        };
        let declared = DeclaredKeys::from([(ArtifactKind::Mod, [BAND.to_string()].into())]);
        let run = ConsentPolicies::new(&inputs, consent::load(home.path(), ws).as_ref(), &declared);
        assert_eq!(run.mods.verdict("band", &band()), MOD_NOT_ASKED);
    }

    #[test]
    fn the_mods_flag_off_stops_mods_and_nothing_else() {
        let covering: &[&str] = &[BAND, HOOK];
        for flag in [None, Some(true)] {
            let run = ModRun {
                mods: false,
                flag,
                record: Some(covering),
                ..ModRun::default()
            }
            .policies();
            assert_eq!(
                run.mods.verdict("band", &band()),
                Some(Arming::NotArmed(NotArmedReason::FeatureOff)),
                "neither a record nor --trust-workspace reaches past the flag"
            );
            assert!(run.hooks.feature_enabled(), "the hooks flag is its own");
            assert!(run.any_feature_enabled());
        }
        let on = ModRun::default().policies();
        assert!(on.mods.feature_enabled(), "positive control");
    }

    #[test]
    fn the_flag_pair_outranks_the_record_both_ways() {
        let covering: &[&str] = &[BAND];
        let denied = ModRun {
            flag: Some(false),
            record: Some(covering),
            ..ModRun::default()
        }
        .policies();
        assert_eq!(
            denied.mods.verdict("band", &band()),
            Some(Arming::NotArmed(NotArmedReason::FlagDenied)),
            "a typed refusal beats a covering record"
        );
        let trusted = ModRun {
            flag: Some(true),
            ..ModRun::default()
        }
        .policies();
        assert_eq!(
            trusted.mods.verdict("band", &band()),
            Some(Arming::Armed(GrantSource::TrustHooksFlag)),
            "a typed grant beats an absent record"
        );
    }

    #[test]
    fn a_mod_over_plain_http_is_gated_even_with_a_record() {
        let downgraded = RegistryConfig {
            oci: Some("evil.dev".to_string()),
            insecure: true,
            ..RegistryConfig::default()
        };
        let covering: &[&str] = &["band@evil.dev/acme/band", BAND];
        let run = ModRun {
            record: Some(covering),
            declared_mods: &["band@evil.dev/acme/band"],
            registries: std::slice::from_ref(&downgraded),
            ..ModRun::default()
        }
        .policies();
        assert_eq!(
            run.mods.verdict("band", &registry_source("evil.dev", "acme/band")),
            Some(Arming::NotArmed(NotArmedReason::InsecureTransport))
        );
        assert_eq!(
            run.mods.verdict("band", &band()),
            WORKSPACE_GRANT,
            "positive control: an HTTPS host under the same record writes"
        );
    }

    #[test]
    fn a_key_the_record_held_before_the_gesture_is_not_added() {
        let mut run = ModRun::default().policies();
        let added = DeclaredKeys::from([(ArtifactKind::Mod, [BAND.to_string()].into())]);
        run.note_added(&added, &BTreeSet::from([BAND.to_string()]));
        assert!(run.gesture_added().is_empty());
        run.note_added(&added, &BTreeSet::new());
        assert_eq!(run.gesture_added(), &BTreeSet::from([BAND.to_string()]));
    }

    #[test]
    fn the_policy_exposes_what_the_gesture_added() {
        let mut run = ModRun::default().policies();
        assert!(run.gesture_added().is_empty());
        let added = DeclaredKeys::from([(ArtifactKind::Mod, [BAND.to_string()].into())]);
        run.adopt_consent(&added, [BAND.to_string()].into());
        assert_eq!(run.gesture_added(), &BTreeSet::from([BAND.to_string()]));
        assert_eq!(
            run.mods.verdict("band", &band()),
            Some(Arming::Armed(GrantSource::ConsentPrompt))
        );
    }

    const NATIVE_ENTRY: &str = "nk@ghcr.io/acme/nk#claude.hooks";

    fn native_policy(native_keys: bool, flag: Option<bool>, record: Option<&[&str]>, declared: &[&str]) -> HookPolicy {
        let workspace = Path::new("/w/proj");
        let flags = ExperimentalOptions {
            native_keys,
            ..Default::default()
        };
        let record = record.map(|keys| ConsentRecord {
            v: consent::ConsentVersion::V2,
            workspace: workspace.to_path_buf(),
            sources: keys.iter().map(ToString::to_string).collect(),
            consented_at: "2026-11-04T10:00:00Z".to_string(),
        });
        let inputs = ConsentInputs {
            flags: &flags,
            flag,
            interactivity: Interactivity::NonInteractive,
            scope: ConfigScope::Project,
            workspace,
            registries: &[],
        };
        let declared = DeclaredKeys::from([(ArtifactKind::Agent, declared.iter().map(ToString::to_string).collect())]);
        ConsentPolicies::new(&inputs, record.as_ref(), &declared)
            .hooks
            .native()
            .cloned()
            .unwrap()
    }

    #[test]
    fn a_native_entry_the_record_names_is_armed_and_a_changed_one_is_drifted() {
        let policy = native_policy(true, None, Some(&[NATIVE_ENTRY]), &[NATIVE_ENTRY]);
        assert_eq!(
            policy.native_verdict(Some(NATIVE_ENTRY), Some("ghcr.io")),
            Arming::Armed(GrantSource::WorkspaceConsent)
        );

        let wider = "nk@ghcr.io/acme/nk#claude.hooks,claude.mcpServers";
        let policy = native_policy(true, None, Some(&[NATIVE_ENTRY]), &[wider]);
        assert_eq!(
            policy.native_verdict(Some(wider), Some("ghcr.io")),
            Arming::NotArmed(NotArmedReason::ConsentDrifted),
            "a new gated field is a new question"
        );
    }

    #[test]
    fn a_native_package_with_no_record_and_no_flag_is_not_armed() {
        let policy = native_policy(true, None, None, &[NATIVE_ENTRY]);
        let verdict = policy.native_verdict(Some(NATIVE_ENTRY), Some("ghcr.io"));
        assert!(
            matches!(verdict, Arming::ConsentRequired | Arming::NotArmed(_)),
            "{verdict:?}"
        );
        assert!(!matches!(verdict, Arming::Armed(_)));
    }

    #[test]
    fn the_run_flag_pair_answers_for_a_path_source_in_both_directions() {
        let on = native_policy(true, Some(true), None, &[]);
        assert!(matches!(on.native_verdict(None, None), Arming::Armed(_)));

        let off = native_policy(true, Some(false), Some(&[NATIVE_ENTRY]), &[]);
        assert_eq!(
            off.native_verdict(Some(NATIVE_ENTRY), None),
            Arming::NotArmed(NotArmedReason::FlagDenied),
            "an explicit deny outranks the record"
        );
    }

    #[test]
    fn a_path_source_is_never_armed_by_the_record() {
        let policy = native_policy(true, None, Some(&[NATIVE_ENTRY]), &[NATIVE_ENTRY]);
        assert_eq!(
            policy.native_verdict(None, None),
            Arming::NotArmed(NotArmedReason::NoTtyToAsk)
        );
    }

    #[test]
    fn a_refused_home_outranks_the_record_and_the_run_flag() {
        use crate::install::hook_registrar::ArmRefusal;
        for flag in [None, Some(true)] {
            let mut policy = native_policy(true, flag, Some(&[NATIVE_ENTRY]), &[NATIVE_ENTRY]);
            policy.refuse_home(ArmRefusal::GrimHomeInWorkspace);
            assert_eq!(
                policy.native_verdict(Some(NATIVE_ENTRY), None),
                Arming::NotArmed(NotArmedReason::GrimHomeRefused(ArmRefusal::GrimHomeInWorkspace)),
                "{flag:?}"
            );
            assert_eq!(
                native_reason_slug(NotArmedReason::GrimHomeRefused(ArmRefusal::GrimHomeInWorkspace)),
                "grim-home-in-workspace"
            );
        }
    }

    #[test]
    fn the_feature_flag_off_answers_before_the_record() {
        let policy = native_policy(false, Some(true), Some(&[NATIVE_ENTRY]), &[NATIVE_ENTRY]);
        assert_eq!(
            policy.native_verdict(Some(NATIVE_ENTRY), None),
            Arming::NotArmed(NotArmedReason::FeatureOff)
        );
    }

    fn field(client: crate::install::client_target::ClientTarget, name: &str, class: NativeClass) -> NativeField {
        NativeField {
            client,
            kind: ArtifactKind::Agent,
            key: format!("native.{client}.{name}"),
            field: name.to_string(),
            class,
        }
    }

    use crate::install::native::NativeClass;

    #[test]
    fn the_skip_message_names_what_the_field_does_and_the_remedy() {
        let grim = Invocation::WALKED;
        let claude = crate::install::client_target::ClientTarget::Claude;
        let running = [field(claude, "hooks", NativeClass::CommandRunning)];
        let unknown = [field(claude, "frobnicate", NativeClass::Unknown)];

        let text = native_skip_message(
            ArtifactKind::Agent,
            "nk",
            "claude",
            &running,
            NotArmedReason::NoTtyToAsk,
            false,
            &grim,
        );
        assert!(
            text.contains("run commands") && text.contains("consent allow"),
            "{text}"
        );

        let text = native_skip_message(
            ArtifactKind::Agent,
            "nk",
            "claude",
            &unknown,
            NotArmedReason::NoTtyToAsk,
            false,
            &grim,
        );
        assert!(
            text.contains("not classified") && !text.contains("run commands"),
            "{text}"
        );

        let text = native_skip_message(
            ArtifactKind::Agent,
            "nk",
            "claude",
            &running,
            NotArmedReason::FeatureOff,
            false,
            &grim,
        );
        assert!(text.contains("options.experimental.native_keys"), "{text}");

        let text = native_skip_message(
            ArtifactKind::Agent,
            "nk",
            "claude",
            &running,
            NotArmedReason::FlagDenied,
            false,
            &grim,
        );
        assert!(text.contains("--no-trust-workspace"), "{text}");

        let text = native_skip_message(
            ArtifactKind::Agent,
            "nk",
            "claude",
            &running,
            NotArmedReason::NoTtyToAsk,
            true,
            &grim,
        );
        assert!(
            text.contains("--trust-workspace") && !text.contains("consent allow"),
            "{text}"
        );
    }
}
