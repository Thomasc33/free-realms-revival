//! Bounded channel-zero SOE reliable sending, without sockets or clock access.
//!
//! The caller passes monotonic milliseconds to `poll` and supplies already
//! decoded ACK packets. Opcode 17 selectively acknowledges one sent sequence;
//! opcode 21 acknowledges the contiguous prefix through a sent sequence. This
//! follows pinned Sanctuary's Ack1/AckAll1 behavior; old LibSOE misleadingly
//! names opcode 17 an out-of-order notice. Neither form can release unsent data.

use std::collections::VecDeque;
use std::fmt;

use crate::soe::{
    Codec, Error, Packet, CUMULATIVE_ACK, MAX_LOGICAL_MESSAGE, RELIABLE_DATA, RELIABLE_FRAGMENT,
    SELECTIVE_ACK,
};

/// Packets sent again at once, and how many groups fit in one `retry_ms`. A client that is busy drawing
/// reads its small socket buffer late: the whole window at once only fills it with copies.
const RESEND_GROUP: usize = 8;
const RESEND_GROUPS: u64 = 5;
/// Retries at the full rate; then each waits twice as long as the last, up to eight times `retry_ms`.
const QUICK_RETRIES: u32 = 2;

#[derive(Debug, Clone, Copy)]
pub struct SenderConfig {
    pub datagram_limit: usize,
    /// Sequence span, including selectively acknowledged holes. Must be <32768.
    pub window: usize,
    pub max_message: usize,
    /// Retained bytes: in-flight packets as encoded, unsent messages as if sent uncompressed.
    pub max_queued_bytes: usize,
    /// Wait before the first retries; it doubles while nothing is acknowledged.
    pub retry_ms: u64,
    /// Retransmissions after the first send with no progress. Zero allows only the initial send.
    pub max_retries: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError {
    InvalidConfiguration,
    EmptyMessage,
    MessageTooLarge,
    QueueFull,
    Codec(Error),
    /// Malformed, stale, duplicate or future ACK. State is unchanged. Callers
    /// may ignore these because duplicated UDP acknowledgements are expected.
    InvalidAcknowledgement,
    ClockWentBackwards,
    RetryLimit {
        sequence: u16,
    },
    SenderFailed,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidConfiguration => write!(f, "invalid reliable sender configuration"),
            Self::EmptyMessage => write!(f, "empty reliable application message"),
            Self::MessageTooLarge => write!(f, "application message exceeds sender limit"),
            Self::QueueFull => write!(f, "reliable send queue byte limit exceeded"),
            Self::Codec(error) => write!(f, "SOE encoding: {error}"),
            Self::InvalidAcknowledgement => write!(f, "ACK does not identify a sent packet"),
            Self::ClockWentBackwards => write!(f, "sender poll time went backwards"),
            Self::RetryLimit { sequence } => {
                write!(f, "retry limit reached for sequence {sequence}")
            }
            Self::SenderFailed => write!(f, "reliable sender failed; a new session is required"),
        }
    }
}

impl std::error::Error for SendError {}

/// An unsent message. Its packets are encoded when the window has room for them: a login queues
/// hundreds, and compressing them all at once held up every other session.
struct Queued {
    message: Vec<u8>,
    /// Message bytes already sent as fragments.
    offset: usize,
}

struct Pending {
    sequence: u16,
    // A selective ACK releases retained bytes but keeps its sequence-span slot
    // until all preceding packets are acknowledged.
    wire: Option<Vec<u8>>,
    sent_at: u64,
    retries: u32,
}

impl Pending {
    fn due(&self, now_ms: u64, retry_ms: u64) -> bool {
        let doubled = self.retries.saturating_sub(QUICK_RETRIES).min(3);
        self.wire.is_some() && now_ms.saturating_sub(self.sent_at) >= retry_ms << doubled
    }
}

pub struct ReliableSender {
    codec: Codec,
    config: SenderConfig,
    data_capacity: usize,
    next_sequence: u16,
    retained_bytes: usize,
    queued: VecDeque<Queued>,
    pending: VecDeque<Pending>,
    last_poll: Option<u64>,
    last_resend: Option<u64>,
    failed: bool,
}

impl ReliableSender {
    pub fn new(codec: Codec, config: SenderConfig) -> Result<Self, SendError> {
        if config.datagram_limit > 65_507
            || config.window == 0
            || config.window >= 0x8000
            || config.max_message == 0
            || config.max_queued_bytes == 0
            || config.retry_ms == 0
        {
            return Err(SendError::InvalidConfiguration);
        }
        let empty_wire = codec
            .encode(RELIABLE_DATA, &[0, 0])
            .map_err(SendError::Codec)?;
        // A first fragment needs four length bytes and at least one data byte.
        if config.datagram_limit < empty_wire.len() + 5
            || codec
                .encode(RELIABLE_FRAGMENT, &[0, 0, 0, 0, 0, 1, 1])
                .is_err()
        {
            return Err(SendError::InvalidConfiguration);
        }
        // (R) Keep transmitted logical messages within the gateway parser's cap.
        let config = SenderConfig {
            max_message: config.max_message.min(MAX_LOGICAL_MESSAGE),
            ..config
        };
        Ok(Self {
            data_capacity: config.datagram_limit - empty_wire.len(),
            codec,
            config,
            next_sequence: 0,
            retained_bytes: 0,
            queued: VecDeque::new(),
            pending: VecDeque::new(),
            last_poll: None,
            last_resend: None,
            failed: false,
        })
    }

    /// Queue a logical application message whole or not at all; `poll` splits it.
    /// Fragment boundaries can differ from legacy LibSOE's 512-byte slices; their total-length prefix and ordered bytes remain equivalent.
    pub fn queue_message(&mut self, message: &[u8]) -> Result<(), SendError> {
        if self.failed {
            return Err(SendError::SenderFailed);
        }
        if message.is_empty() {
            return Err(SendError::EmptyMessage);
        }
        if message.len() > self.config.max_message || message.len() > u32::MAX as usize {
            return Err(SendError::MessageTooLarge);
        }
        let charge = self.unsent_bytes(message.len());
        if charge > self.config.max_queued_bytes.saturating_sub(self.retained_bytes) {
            return Err(SendError::QueueFull);
        }
        self.retained_bytes += charge;
        self.queued.push_back(Queued {
            message: message.to_vec(),
            offset: 0,
        });
        Ok(())
    }

    /// Packets `length` message bytes need if none has to shrink.
    fn packets_for(&self, length: usize) -> usize {
        length.div_ceil(self.data_capacity)
    }

    fn unsent_bytes(&self, length: usize) -> usize {
        length + self.packets_for(length) * (self.config.datagram_limit - self.data_capacity)
    }

    /// Encode the next packet of the oldest unsent message.
    fn next_packet(&mut self) -> Result<Option<(u16, Vec<u8>)>, SendError> {
        let Some(queued) = self.queued.front() else {
            return Ok(None);
        };
        let (message, offset) = (&queued.message, queued.offset);
        let sequence = self.next_sequence;
        let mut whole = None;
        if offset == 0 && message.len() <= self.data_capacity {
            let mut payload = sequence.to_be_bytes().to_vec();
            payload.extend_from_slice(message);
            match self.codec.encode(RELIABLE_DATA, &payload) {
                Ok(wire) if wire.len() <= self.config.datagram_limit => whole = Some(wire),
                Ok(_) | Err(Error::PayloadTooLarge | Error::DatagramTooLarge) => {}
                Err(error) => return Err(SendError::Codec(error)),
            }
        }
        let (wire, take) = match whole {
            Some(wire) => (wire, message.len()),
            None => self.fragment(message, offset, sequence)?,
        };
        let (length, sent) = (message.len(), offset + take);
        self.retained_bytes -= self.unsent_bytes(length - offset);
        self.retained_bytes += self.unsent_bytes(length - sent) + wire.len();
        self.next_sequence = sequence.wrapping_add(1);
        if sent == length {
            self.queued.pop_front();
        } else if let Some(queued) = self.queued.front_mut() {
            queued.offset = sent;
        }
        Ok(Some((sequence, wire)))
    }

    /// The fragment at `offset` and how many message bytes it carries.
    fn fragment(
        &self,
        message: &[u8],
        offset: usize,
        sequence: u16,
    ) -> Result<(Vec<u8>, usize), SendError> {
        let first = offset == 0;
        let capacity = self.data_capacity - if first { 4 } else { 0 };
        let mut take = capacity.min(message.len() - offset);
        loop {
            if take == 0 {
                return Err(SendError::InvalidConfiguration);
            }
            let mut payload = sequence.to_be_bytes().to_vec();
            if first {
                payload.extend_from_slice(&(message.len() as u32).to_be_bytes());
            }
            payload.extend_from_slice(&message[offset..offset + take]);
            match self.codec.encode(RELIABLE_FRAGMENT, &payload) {
                Ok(wire) if wire.len() <= self.config.datagram_limit => return Ok((wire, take)),
                Ok(wire) => {
                    // Zlib can expand incompressible data. Shrink by at
                    // least the observed excess, then verify again.
                    take = take.saturating_sub((wire.len() - self.config.datagram_limit).max(1));
                }
                Err(Error::PayloadTooLarge | Error::DatagramTooLarge) => take /= 2,
                Err(error) => return Err(SendError::Codec(error)),
            }
        }
    }

    /// Return due retries and newly available window packets. Polling does not
    /// assume delivery: returned bytes stay retained until acknowledged. Retry
    /// exhaustion is terminal; create a new sender for a new session.
    pub fn poll(&mut self, now_ms: u64) -> Result<Vec<Vec<u8>>, SendError> {
        if self.failed {
            return Err(SendError::SenderFailed);
        }
        if self.last_poll.is_some_and(|previous| now_ms < previous) {
            return Err(SendError::ClockWentBackwards);
        }
        for packet in &self.pending {
            if packet.due(now_ms, self.config.retry_ms)
                && packet.retries >= self.config.max_retries
            {
                self.failed = true;
                return Err(SendError::RetryLimit {
                    sequence: packet.sequence,
                });
            }
        }
        self.last_poll = Some(now_ms);
        let mut output = Vec::new();
        let gap = self.config.retry_ms / RESEND_GROUPS;
        if self.last_resend.is_none_or(|last| now_ms.saturating_sub(last) >= gap) {
            let due = |packet: &&mut Pending| packet.due(now_ms, self.config.retry_ms);
            for packet in self.pending.iter_mut().filter(due).take(RESEND_GROUP) {
                output.extend(packet.wire.clone());
                packet.sent_at = now_ms;
                packet.retries += 1;
                self.last_resend = Some(now_ms);
            }
        }
        while self.pending.len() < self.config.window {
            let next = self.next_packet().inspect_err(|_| self.failed = true)?;
            let Some((sequence, wire)) = next else {
                break;
            };
            output.push(wire.clone());
            self.pending.push_back(Pending {
                sequence,
                wire: Some(wire),
                sent_at: now_ms,
                retries: 0,
            });
        }
        Ok(output)
    }

    /// ACK input must already have passed the session codec's integrity checks.
    /// Unknown/duplicate/stale/future ACKs return InvalidAcknowledgement without
    /// changing state. They should normally be ignored by the socket owner.
    pub fn acknowledge(&mut self, packet: &Packet) -> Result<(), SendError> {
        if self.failed {
            return Err(SendError::SenderFailed);
        }
        if !matches!(packet.opcode, CUMULATIVE_ACK | SELECTIVE_ACK) || packet.payload.len() != 2 {
            return Err(SendError::InvalidAcknowledgement);
        }
        let sequence = u16::from_be_bytes([packet.payload[0], packet.payload[1]]);
        let Some(position) = self
            .pending
            .iter()
            .position(|pending| pending.sequence == sequence)
        else {
            return Err(SendError::InvalidAcknowledgement);
        };
        if packet.opcode == SELECTIVE_ACK {
            let Some(wire) = self.pending[position].wire.take() else {
                return Err(SendError::InvalidAcknowledgement);
            };
            self.retained_bytes -= wire.len();
        } else {
            for acknowledged in self.pending.drain(..=position) {
                if let Some(wire) = acknowledged.wire {
                    self.retained_bytes -= wire.len();
                }
            }
            // The other side is slow, not gone.
            for packet in &mut self.pending {
                packet.retries = packet.retries.min(QUICK_RETRIES);
            }
        }
        while self
            .pending
            .front()
            .is_some_and(|packet| packet.wire.is_none())
        {
            self.pending.pop_front();
        }
        Ok(())
    }

    /// Includes unsent packets and sent packets still awaiting acknowledgement.
    pub fn pending_packets(&self) -> usize {
        self.queued
            .iter()
            .map(|queued| self.packets_for(queued.message.len() - queued.offset))
            .sum::<usize>()
            + self
                .pending
                .iter()
                .filter(|packet| packet.wire.is_some())
                .count()
    }

    pub fn is_idle(&self) -> bool {
        self.pending_packets() == 0
    }
}
