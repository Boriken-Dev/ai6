//! What a sign-in may use now, and why a step was refused, in values any format carries.

use coqui_access::guatiao::{FromValue, Schema, ToValue};
use coqui_access::{Offer, SignInDecision, methods};

use crate::Enrolment;

/// Whether a person may set up the step a sign-in waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ToValue, FromValue, Schema)]
#[map(crate = coqui_access::guatiao, rename_all = "snake_case")]
pub enum Setup {
    /// They may set it up now, before the sign-in goes on (`enrol_first`).
    Allowed,
    /// Somebody else must set it up for them.
    Administrator,
}

/// What a sign-in may use now: the methods to show, and whether it is a later step.
///
/// Built from a decision ([`Offered::first`]) or from the steps a waiting sign-in still needs
/// ([`Offered::next`]), and sent as it is: a host keeps its routes and its wire format, and
/// every product reads the same meaning.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = coqui_access::guatiao)]
#[non_exhaustive]
pub struct Offered {
    /// The methods, each once, in the order the decision names them; what the host cannot do
    /// now is left out.
    pub methods: Vec<String>,
    /// A sign-in waits for this step. False: a sign-in begins.
    #[map(default)]
    pub next: bool,
    /// Seconds until a waiting sign-in ends, never negative; only for a waiting one.
    pub ends_in_s: Option<u64>,
    /// The step needs a factor this person has not set up.
    pub setup: Option<Setup>,
    /// Whether the request carried a certificate, where the host can tell; `None` where not.
    pub certificate: Option<bool>,
}

fn kept(offers: &[Offer], usable: impl Fn(&Offer) -> bool) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for offer in offers {
        if usable(offer) && !names.contains(&offer.method) {
            names.push(offer.method.clone());
        }
    }
    names
}

impl Offered {
    /// What a sign-in that begins may use: the decision's methods that `usable` accepts.
    pub fn first(decision: &SignInDecision, usable: impl Fn(&Offer) -> bool) -> Self {
        Self {
            methods: kept(&decision.methods, usable),
            next: false,
            ends_in_s: None,
            setup: None,
            certificate: None,
        }
    }

    /// What a waiting sign-in may use: the `offers` of `Next::More` of `coqui-access-kit`
    /// that `usable` accepts, with `ends` and `now` in Unix seconds. A sign-in that has
    /// already ended is 0 seconds from its end.
    pub fn next(offers: &[Offer], ends: i64, now: i64, usable: impl Fn(&Offer) -> bool) -> Self {
        Self {
            methods: kept(offers, usable),
            next: true,
            ends_in_s: Some(u64::try_from(ends.saturating_sub(now)).unwrap_or(0)),
            setup: None,
            certificate: None,
        }
    }

    /// Whether the request carried a certificate, for a host that can tell.
    #[must_use]
    pub fn certificate(mut self, carried: Option<bool>) -> Self {
        self.certificate = carried;
        self
    }

    /// Says whether the person may set up the one-time code offered, from the answer of
    /// [`enrolment`](crate::enrolment) and whether `enrol_first` is allowed to them.
    ///
    /// Nothing is asked here. `NotEnrolled` is [`Setup::Allowed`] with leave to enrol first and
    /// [`Setup::Administrator`] without; `Reset` is `Administrator`; `Enrolled` and `CannotTell`
    /// say nothing. Without a one-time code (`totp`) among the methods nothing is said either.
    #[must_use]
    pub fn setup(mut self, enrolment: Enrolment, may_enrol_first: bool) -> Self {
        self.setup = if !self.methods.iter().any(|m| m == methods::TOTP) {
            None
        } else {
            match enrolment {
                Enrolment::NotEnrolled if may_enrol_first => Some(Setup::Allowed),
                Enrolment::NotEnrolled | Enrolment::Reset => Some(Setup::Administrator),
                Enrolment::Enrolled | Enrolment::CannotTell => None,
            }
        };
        self
    }
}

/// Why a step was refused, in words a program compares.
///
/// [`Failed`](Refusal::Failed) is one answer for a wrong password, a wrong code, an unknown name
/// and somebody else's credential. The others say nothing about an account that its owner does
/// not know already; [`Disabled`](Refusal::Disabled) is given only after a right credential.
/// A value is its word in snake case, in any format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ToValue, FromValue, Schema)]
#[map(crate = coqui_access::guatiao, rename_all = "snake_case")]
pub enum Refusal {
    /// The credential was not accepted.
    Failed,
    /// The waiting sign-in is gone: begin again.
    Ended,
    /// That method is not offered now.
    NotOffered,
    /// Too many attempts: wait.
    TooManyAttempts,
    /// Try again: the step is kept.
    Unavailable,
    /// The request carried no certificate.
    NoCertificate,
    /// The certificate has expired.
    CertificateExpired,
    /// The certificate is not enrolled.
    CertificateNotEnrolled,
    /// The account is disabled; said only after a right credential.
    Disabled,
}

impl Refusal {
    /// Every refusal, in declaration order.
    pub const ALL: [Self; 9] = [
        Self::Failed,
        Self::Ended,
        Self::NotOffered,
        Self::TooManyAttempts,
        Self::Unavailable,
        Self::NoCertificate,
        Self::CertificateExpired,
        Self::CertificateNotEnrolled,
        Self::Disabled,
    ];

    /// The word, as sent.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Ended => "ended",
            Self::NotOffered => "not_offered",
            Self::TooManyAttempts => "too_many_attempts",
            Self::Unavailable => "unavailable",
            Self::NoCertificate => "no_certificate",
            Self::CertificateExpired => "certificate_expired",
            Self::CertificateNotEnrolled => "certificate_not_enrolled",
            Self::Disabled => "disabled",
        }
    }

    /// The refusal a word names; `None` for another word.
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.as_str() == word)
    }
}
