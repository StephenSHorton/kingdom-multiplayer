//! Message validator: kind whitelist, direction, channel + reliability binding, size
//! caps, per-peer rate limits, session id and sequence checks. The sender identity is
//! never read from a message; callers pass the connection's peer.

use crate::limits::{channel, Reliability, CHANNEL_COUNT};
use crate::wire::{kind, Envelope, MAX_HELLO, MAX_PAYLOAD};
use std::collections::HashMap;

/// Largest MOD_STATE payload (mod id header included).
pub const MAX_MOD_STATE: usize = crate::limits::MAX_UNRELIABLE - crate::wire::HEADER_LEN - crate::mux::FWD_HEADER;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rate {
    pub msgs_per_s: f64,
    pub msg_burst: f64,
    pub bytes_per_s: f64,
    pub byte_burst: f64,
}

impl Rate {
    pub const fn new(msgs_per_s: f64, msg_burst: f64, bytes_per_s: f64, byte_burst: f64) -> Self {
        Rate { msgs_per_s, msg_burst, bytes_per_s, byte_burst }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KindRule {
    pub kind: u8,
    pub channel: u8,
    pub reliability: Reliability,
    pub max_payload: usize,
    pub from_client: bool,
    pub from_host: bool,
    pub rate: Rate,
}

/// The whitelist. Generous defaults: real traffic rates are unknown until the M3
/// capture, and a world sync must never trip a limit.
#[derive(Clone, Debug)]
pub struct Rules {
    rules: HashMap<u8, KindRule>,
}

const R: Reliability = Reliability::ReliableOrdered;
const U: Reliability = Reliability::Unreliable;

impl Default for Rules {
    fn default() -> Self {
        let ctl = Rate::new(50.0, 100.0, 64_000.0, 128_000.0);
        let mut r = Rules { rules: HashMap::new() };
        let mut add = |kind, channel, reliability, max_payload, from_client, from_host, rate| {
            r.rules.insert(kind, KindRule { kind, channel, reliability, max_payload, from_client, from_host, rate });
        };
        add(kind::HELLO, channel::CONTROL, R, MAX_HELLO, true, false, ctl);
        add(kind::WELCOME, channel::CONTROL, R, 64 * 1024, false, true, ctl);
        add(kind::REJECT, channel::CONTROL, R, 512, false, true, ctl);
        add(kind::PEER_JOINED, channel::CONTROL, R, 512, false, true, ctl);
        add(kind::PEER_LEFT, channel::CONTROL, R, 2, false, true, ctl);
        add(kind::PING, channel::STATE, U, 8, true, true, ctl);
        add(kind::PONG, channel::STATE, U, 8, true, true, ctl);
        add(kind::GAME, channel::GAME, R, MAX_PAYLOAD, true, true, Rate::new(4000.0, 8000.0, 8e6, 16e6));
        add(kind::BULK, channel::BULK, R, MAX_PAYLOAD, true, true, Rate::new(500.0, 1000.0, 128e6, 256e6));
        add(kind::STATE, channel::STATE, U, crate::limits::MAX_UNRELIABLE - crate::wire::HEADER_LEN, true, true, Rate::new(500.0, 1000.0, 2e6, 4e6));
        // Mod channels: both carry `mod id str | body` (wire::encode_mod_msg).
        add(kind::MOD_RELIABLE, channel::BULK, R, MAX_PAYLOAD, true, true, Rate::new(500.0, 1000.0, 16e6, 32e6));
        // Host -> clients only. The cap leaves room for the mux forward header, so a message to a
        // second copy forwarded through another client still fits one datagram.
        add(kind::MOD_STATE, channel::STATE, U, MAX_MOD_STATE, false, true, Rate::new(200.0, 400.0, 1e6, 2e6));
        r
    }
}

impl Rules {
    /// Adds or replaces an application kind (>= `kind::APP_FIRST`).
    pub fn set(&mut self, rule: KindRule) -> Result<(), &'static str> {
        if rule.kind < kind::APP_FIRST {
            return Err("session kinds are fixed");
        }
        if rule.channel >= CHANNEL_COUNT {
            return Err("bad channel");
        }
        self.rules.insert(rule.kind, rule);
        Ok(())
    }
    pub fn get(&self, kind: u8) -> Option<&KindRule> {
        self.rules.get(&kind)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Violation {
    Malformed,
    UnknownKind(u8),
    WrongDirection(u8),
    WrongChannel { kind: u8, channel: u8 },
    WrongReliability(u8),
    TooLarge { kind: u8, len: usize, max: usize },
    BadSession,
    SeqGap { channel: u8, expected: u32, got: u32 },
    RateLimited(u8),
    UnexpectedHello,
    NotFromHost,
}

impl Violation {
    /// Whether this message was on a reliable channel: dropping it breaks the stream.
    pub fn breaks_stream(&self, reliability: Reliability) -> bool {
        reliability == Reliability::ReliableOrdered
    }
}

#[derive(Clone, Copy, Debug)]
struct Bucket {
    msgs: f64,
    bytes: f64,
    last_ms: u64,
}

/// Outcome of a passed check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Deliver,
    /// Stale or duplicate unreliable message: drop quietly (reordering is legal there).
    Stale,
}

fn slot(channel: u8, rel: Reliability) -> usize {
    channel as usize * 2 + if rel == Reliability::Unreliable { 1 } else { 0 }
}

/// Per-sender sequence counters (one per channel x reliability).
#[derive(Clone, Debug, Default)]
pub struct SeqOut([u32; CHANNEL_COUNT as usize * 2]);

impl SeqOut {
    pub fn next(&mut self, channel: u8, rel: Reliability) -> u32 {
        let s = &mut self.0[slot(channel, rel)];
        let v = *s;
        *s = s.wrapping_add(1);
        v
    }
}

/// Per-connection receive-side state.
#[derive(Clone, Debug, Default)]
pub struct PeerValidator {
    buckets: HashMap<u8, Bucket>,
    /// Reliable: next expected seq. Unreliable: last seen + 1 (0 = none yet).
    seq_in: [u32; CHANNEL_COUNT as usize * 2],
}

impl PeerValidator {
    /// Full check of one message received from the other side.
    /// `from_host`: the sender is the host (client-side validation).
    #[allow(clippy::too_many_arguments)]
    pub fn check(
        &mut self,
        rules: &Rules,
        from_host: bool,
        env: &Envelope<'_>,
        channel: u8,
        reliability: Reliability,
        session: u64,
        now_ms: u64,
    ) -> Result<Verdict, Violation> {
        let rule = rules.get(env.kind).ok_or(Violation::UnknownKind(env.kind))?;
        if (from_host && !rule.from_host) || (!from_host && !rule.from_client) {
            return Err(Violation::WrongDirection(env.kind));
        }
        if env.kind == kind::HELLO {
            return Err(Violation::UnexpectedHello);
        }
        if channel != rule.channel {
            return Err(Violation::WrongChannel { kind: env.kind, channel });
        }
        if reliability != rule.reliability {
            return Err(Violation::WrongReliability(env.kind));
        }
        if env.payload.len() > rule.max_payload {
            return Err(Violation::TooLarge { kind: env.kind, len: env.payload.len(), max: rule.max_payload });
        }
        if env.session != session {
            return Err(Violation::BadSession);
        }
        let s = slot(channel, reliability);
        match reliability {
            Reliability::ReliableOrdered => {
                if env.seq != self.seq_in[s] {
                    return Err(Violation::SeqGap { channel, expected: self.seq_in[s], got: env.seq });
                }
                self.seq_in[s] = self.seq_in[s].wrapping_add(1);
            }
            Reliability::Unreliable => {
                let next = env.seq.wrapping_add(1);
                // seq_in holds last+1; anything not newer is stale.
                if self.seq_in[s] != 0 && next.wrapping_sub(self.seq_in[s]) as i32 <= 0 {
                    return Ok(Verdict::Stale);
                }
                self.seq_in[s] = next;
            }
        }
        self.rate(rule, env.payload.len(), now_ms)?;
        Ok(Verdict::Deliver)
    }

    /// Accounts the HELLO (seq 0 on CONTROL) after the host validated it separately.
    pub fn accept_hello(&mut self) {
        self.seq_in[slot(channel::CONTROL, Reliability::ReliableOrdered)] = 1;
    }

    fn rate(&mut self, rule: &KindRule, len: usize, now_ms: u64) -> Result<(), Violation> {
        let b = self.buckets.entry(rule.kind).or_insert(Bucket { msgs: rule.rate.msg_burst, bytes: rule.rate.byte_burst, last_ms: now_ms });
        let dt = now_ms.saturating_sub(b.last_ms) as f64 / 1000.0;
        b.last_ms = now_ms;
        b.msgs = (b.msgs + dt * rule.rate.msgs_per_s).min(rule.rate.msg_burst);
        b.bytes = (b.bytes + dt * rule.rate.bytes_per_s).min(rule.rate.byte_burst);
        if b.msgs < 1.0 || b.bytes < len as f64 {
            return Err(Violation::RateLimited(rule.kind));
        }
        b.msgs -= 1.0;
        b.bytes -= len as f64;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Envelope;

    fn env(kind: u8, session: u64, seq: u32, payload: &[u8]) -> Envelope<'_> {
        Envelope { kind, origin: 0, session, seq, payload }
    }

    #[test]
    fn whitelist_direction_channel_size() {
        let rules = Rules::default();
        let mut v = PeerValidator::default();
        let rel = Reliability::ReliableOrdered;
        assert_eq!(v.check(&rules, false, &env(200, 5, 0, b""), 1, rel, 5, 0), Err(Violation::UnknownKind(200)));
        assert_eq!(v.check(&rules, false, &env(kind::WELCOME, 5, 0, b""), 0, rel, 5, 0), Err(Violation::WrongDirection(kind::WELCOME)));
        assert_eq!(v.check(&rules, false, &env(kind::GAME, 5, 0, b""), 2, rel, 5, 0), Err(Violation::WrongChannel { kind: kind::GAME, channel: 2 }));
        assert_eq!(v.check(&rules, false, &env(kind::GAME, 5, 0, b""), 1, Reliability::Unreliable, 5, 0), Err(Violation::WrongReliability(kind::GAME)));
        assert_eq!(v.check(&rules, false, &env(kind::PING, 5, 0, &[0; 9]), 3, Reliability::Unreliable, 5, 0), Err(Violation::TooLarge { kind: kind::PING, len: 9, max: 8 }));
        assert_eq!(v.check(&rules, false, &env(kind::GAME, 6, 0, b""), 1, rel, 5, 0), Err(Violation::BadSession));
        assert_eq!(v.check(&rules, false, &env(kind::HELLO, 5, 0, b""), 0, rel, 5, 0), Err(Violation::UnexpectedHello));
        assert_eq!(v.check(&rules, false, &env(kind::GAME, 5, 0, b"x"), 1, rel, 5, 0), Ok(Verdict::Deliver));
    }

    #[test]
    fn reliable_seq_must_be_contiguous() {
        let rules = Rules::default();
        let mut v = PeerValidator::default();
        let rel = Reliability::ReliableOrdered;
        assert!(v.check(&rules, false, &env(kind::GAME, 1, 0, b""), 1, rel, 1, 0).is_ok());
        assert!(v.check(&rules, false, &env(kind::GAME, 1, 1, b""), 1, rel, 1, 0).is_ok());
        assert_eq!(v.check(&rules, false, &env(kind::GAME, 1, 1, b""), 1, rel, 1, 0), Err(Violation::SeqGap { channel: 1, expected: 2, got: 1 }));
        assert_eq!(v.check(&rules, false, &env(kind::GAME, 1, 5, b""), 1, rel, 1, 0), Err(Violation::SeqGap { channel: 1, expected: 2, got: 5 }));
        // Independent per channel.
        assert!(v.check(&rules, false, &env(kind::BULK, 1, 0, b""), 2, rel, 1, 0).is_ok());
    }

    #[test]
    fn unreliable_stale_dropped_quietly() {
        let rules = Rules::default();
        let mut v = PeerValidator::default();
        let u = Reliability::Unreliable;
        assert_eq!(v.check(&rules, false, &env(kind::STATE, 1, 0, b""), 3, u, 1, 0), Ok(Verdict::Deliver));
        assert_eq!(v.check(&rules, false, &env(kind::STATE, 1, 5, b""), 3, u, 1, 0), Ok(Verdict::Deliver));
        assert_eq!(v.check(&rules, false, &env(kind::STATE, 1, 3, b""), 3, u, 1, 0), Ok(Verdict::Stale));
        assert_eq!(v.check(&rules, false, &env(kind::STATE, 1, 5, b""), 3, u, 1, 0), Ok(Verdict::Stale));
        assert_eq!(v.check(&rules, false, &env(kind::STATE, 1, 6, b""), 3, u, 1, 0), Ok(Verdict::Deliver));
    }

    #[test]
    fn rate_limit_and_refill() {
        let mut rules = Rules::default();
        rules
            .set(KindRule { kind: 40, channel: 1, reliability: Reliability::ReliableOrdered, max_payload: 100, from_client: true, from_host: true, rate: Rate::new(10.0, 5.0, 1e9, 1e9) })
            .unwrap();
        assert!(rules.set(KindRule { kind: kind::PING, ..*rules.get(40).unwrap() }).is_err());
        let mut v = PeerValidator::default();
        let rel = Reliability::ReliableOrdered;
        for i in 0..5 {
            assert!(v.check(&rules, false, &env(40, 1, i, b""), 1, rel, 1, 0).is_ok());
        }
        assert_eq!(v.check(&rules, false, &env(40, 1, 5, b""), 1, rel, 1, 0), Err(Violation::RateLimited(40)));
        // 200 ms later two tokens are back (the failed check above still consumed seq 5).
        assert!(v.check(&rules, false, &env(40, 1, 6, b""), 1, rel, 1, 200).is_ok());
    }
}
