//! **The byte-sink contract**: one framing for *write these bytes there*, so a writer cannot tell
//! what is underneath its output. A terminal, a file and a pipe become substitutable in one
//! capability slot.
//!
//! A sink is a rendezvous capability (`Rendezvous`: an endpoint where a sender waits until a
//! receiver takes its message) that grants the write right (`WRITE`) and nothing else. A writer
//! sends with a one-way send (`SEND`), whose rendezvous is the flow control, and gets no reply. Up
//! to [`MAXIMUM_INLINE_BYTES`] bytes ride in the three message registers with the opcode and the
//! length in the first word, so a write costs one message and touches no memory.
//!
//! | word | holds |
//! |---|---|
//! | first | opcode in bits 63:56 ([`OPERATION_SHIFT`]), reserved bits 55:48, body kind in bits 47:40 ([`KIND_SHIFT`]), severity in bits 39:32 ([`SEVERITY_SHIFT`]), byte count in bits 31:0 |
//! | second | bytes 0 to 7, little-endian |
//! | third | bytes 8 to 15, little-endian |
//!
//! The bytes past the count in the second and third words are reserved, as bits 55:48 are: a
//! writer sends zero in them, and [`Message::decode`] refuses a message with any of them set. They
//! are not a growth slot.

//! # Why this shape
//!
//! - **Registers, not a shared page.** A shared page would give every sink a mapping and a lifetime
//!   rule; sixteen bytes ride free in the registers a `SEND` already has, and a caller chunks longer
//!   writes ([`pack`] says how many it took).
//! - **`SEND`, not `CALL`** (a send that waits for a reply). A writer has no reply to wait for, so a slow sink slows the writer by
//!   the rendezvous alone, and a sink needs no reply capability.
//! - **No per-write error.** A write either reaches the sink or it does not, and the one failure a
//!   writer must tell apart is returned by `SEND` itself: [`SendError::NoSink`] means the slot is
//!   empty and writing into the void is correct; [`SendError::Gone`] means the sink was destroyed
//!   and **the writer must end**, `SIGPIPE` as a return code. A standard library maps them to
//!   `ErrorKind::Unsupported` and `ErrorKind::BrokenPipe`.
//!
//! # What it does not carry
//!
//! No types, no seeking, no reply, no flow-control credit beyond the rendezvous, no version
//! operation (a program declares the pair [`INTERFACE_ID`] and [`VERSION`] where it is spawned), and
//! no meaning for the second and third words of an end-of-stream message: they are reserved, a
//! writer sends zero in both, and [`Message::decode`] refuses a message with either non-zero. A
//! program with a result to report after its stream ends sends it on a channel of its own.
//!

//! # Why `decode` fills a buffer
//!
//! [`Message::decode`] writes a message's bytes into the caller's `[u8; 16]` and returns the
//! count, where a decoder would usually return its result. A sink already holds a buffer to copy
//! into, and a decoder that returns the sixteen bytes by value measured about two thirds slower per
//! message.
//!
//! # Examples
//!
//! A writer splits its bytes into messages, and a sink decodes each one into its buffer.
//!
//! ```
//! use byte_sink_contract::{MAXIMUM_INLINE_BYTES, Message, MessageWords, end_of_stream, pack_chunks};
//!
//! # fn main() -> Result<(), byte_sink_contract::DecodeError> {
//! let mut received = [0u8; 64];
//! let mut got = 0;
//! for words in pack_chunks(b"hello, sink\n") {
//!     let mut buffer = [0u8; MAXIMUM_INLINE_BYTES];
//!     if let Message::Bytes(count) = Message::decode(words, &mut buffer)? {
//!         received[got..got + count].copy_from_slice(&buffer[..count]);
//!         got += count;
//!     }
//! }
//! let end = MessageWords::new(end_of_stream(), 0, 0);
//! assert_eq!(Message::decode(end, &mut [0u8; MAXIMUM_INLINE_BYTES])?, Message::EndOfStream);
//! assert_eq!(&received[..got], b"hello, sink\n");
//! # Ok(())
//! # }
//! ```

#![no_std]

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

/// The opcode's position in the first word: bits 63:56, the same place `file_system_contract` and
/// `terminal_contract` put theirs. One spelling for "the wire contract" across the tree.
pub const OPERATION_SHIFT: u32 = 56;

/// The framing's version: the breaking part in the high 16 bits and the additions part in the low
/// 16, so 1.0 here. It covers the three words and the place of every field in them, the two
/// opcodes, the one body kind, the severity encoding, the reserved bits and bytes, and what
/// [`Message::decode`] refuses.
///
/// A sink refuses every opcode, kind and reserved bit it does not know, and a writer gets no reply
/// to learn that its bytes were refused. So a new opcode, a new kind or a meaning for a reserved
/// bit raises the breaking part, not the additions part. A program's note (the list of interfaces
/// its binary declares) declares the pair ([`INTERFACE_ID`], this number), and whoever spawns and
/// wires it compares them. The contract has no wire operation for versions: a sink is one-way, so
/// there is nothing a writer could `CALL`, and opcode 0 is [`Operation::BYTES`]. A sink that serves
/// two versions does so by accepting both framings.
pub const VERSION: u32 = 1 << 16;

/// This interface's identity in a program's `INTERFACES` note, the list of interfaces its binary
/// declares: 6, naming the byte-sink write
/// framing. The number is this interface's for good: no other interface takes it, and a format
/// change is a new version, never a new number. A program declares the pair of this id and
/// [`VERSION`].
pub const INTERFACE_ID: u64 = 6;

/// A message's opcode, bits 63:56 of its first word. The opcodes are associated constants; a
/// number this contract does not define is still an `Operation`, which [`Message::decode`]
/// refuses.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{Operation, end_of_stream, operation};
///
/// assert_eq!(operation(end_of_stream()), Operation::END_OF_STREAM);
/// assert_eq!(u8::from(Operation::BYTES), 0);
/// assert_eq!(Operation::from(1), Operation::END_OF_STREAM);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Operation(u8);

impl Operation {
    /// **Bytes.** The low 32 bits are the count (0 to [`MAXIMUM_INLINE_BYTES`]); the bytes
    /// themselves are in the second and third words, little-endian, low word first. A zero count is
    /// legal and a sink treats it as nothing, as `write(2)` treats a zero-byte write.
    ///
    /// It is **zero on purpose.** With the opcode at zero, and no kind or severity set, the first
    /// word of a bytes message equals its byte count, so a writer that sends plain text puts the
    /// count in the first word and nothing else.
    #[doc(alias = "OPERATION_BYTES")]
    pub const BYTES: Operation = Operation(0);

    /// **End of stream.** The writer is finished; no more bytes will come. The message is exactly
    /// `(`[`end_of_stream`]`(), 0, 0)`: every bit of the first word below the opcode is zero, and
    /// the second and third words are reserved. A writer sends zero in them, and
    /// [`Message::decode`] refuses anything else, so no writer can make them carry a meaning a sink
    /// would then have to know. A program with a result to report after its stream sends it on a
    /// channel of its own.
    ///
    /// A sink acts on this rather than merely noticing it: a file sink closes its handle, a terminal
    /// sink may draw a prompt, and the reader of a pipe stops reading instead of blocking forever on
    /// a writer that has exited. Without it "the producer is done" would have to be inferred from a
    /// death notification the reader may not be the supervisor for, which is a fact about process
    /// supervision standing in for a fact about a stream.
    #[doc(alias = "eof")]
    #[doc(alias = "OPERATION_END_OF_STREAM")]
    pub const END_OF_STREAM: Operation = Operation(1);
}

impl From<u8> for Operation {
    fn from(number: u8) -> Operation {
        Operation(number)
    }
}

impl From<Operation> for u8 {
    fn from(operation: Operation) -> u8 {
        operation.0
    }
}

impl From<Operation> for u64 {
    fn from(operation: Operation) -> u64 {
        operation.0 as u64
    }
}

/// The most bytes one message carries: two 64-bit words. Not a tuning parameter. It is what fits in
/// the registers a `SEND` already has, and enlarging it means giving a sink a shared page, which is
/// the thing this contract exists to avoid.
pub const MAXIMUM_INLINE_BYTES: usize = 16;

/// The return a send gets when the object its capability named no longer exists, restated here so a
/// writer needs no second crate. Anyone who links the error type that defines the number as well
/// pins the two together with a compile-time assertion.
pub const GONE: i64 = -11;

/// The bits of the first word that are reserved: 55:48, between the opcode and the body kind.
const RESERVED_FIRST_WORD_BITS: u64 = 0xff << 48;

/// Pack an opcode and a length into a message's first word: the opcode in bits 63:56 and the length
/// in bits 31:0.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{Operation, first_word, len, operation};
///
/// let word_zero = first_word(Operation::BYTES, 5);
/// assert_eq!(word_zero, 5);
/// assert_eq!((operation(word_zero), len(word_zero)), (Operation::BYTES, 5));
/// ```
pub const fn first_word(operation: Operation, len: u32) -> u64 {
    ((operation.0 as u64) << OPERATION_SHIFT) | len as u64
}

/// The opcode of a message's first word.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{Operation, end_of_stream, operation};
///
/// assert_eq!(operation(end_of_stream()), Operation::END_OF_STREAM);
/// ```
pub const fn operation(word_zero: u64) -> Operation {
    Operation((word_zero >> OPERATION_SHIFT) as u8)
}

/// The byte count of a message's first word.
///
/// # Examples
///
/// ```
/// let (words, _) = byte_sink_contract::pack(b"abc");
/// assert_eq!(byte_sink_contract::len(words.word_zero), 3);
/// ```
pub const fn len(word_zero: u64) -> usize {
    (word_zero & 0xffff_ffff) as usize
}

/// The first word of an end-of-stream message.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{MAXIMUM_INLINE_BYTES, Message, MessageWords, end_of_stream};
///
/// let end = MessageWords::new(end_of_stream(), 0, 0);
/// assert_eq!(Message::decode(end, &mut [0u8; MAXIMUM_INLINE_BYTES]), Ok(Message::EndOfStream));
/// ```
#[doc(alias = "eof")]
pub const fn end_of_stream() -> u64 {
    first_word(Operation::END_OF_STREAM, 0)
}

/// The three words of one message, in the order a `SEND` carries them: the first word (opcode, body
/// kind, severity and count), then the second and third, which hold the bytes of a bytes message
/// and are reserved in an end of stream. They ride in the three message registers of a `SEND`;
/// this struct names them without tying the contract to a register assignment.
///
/// It converts to and from `[u64; 3]`, in the same order.
///
/// ```
/// use byte_sink_contract::{MessageWords, end_of_stream};
///
/// let words = MessageWords::from([end_of_stream(), 0, 0]);
/// assert_eq!(<[u64; 3]>::from(words), [end_of_stream(), 0, 0]);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MessageWords {
    /// The first word. See [`first_word`].
    pub word_zero: u64,
    /// The second word: bytes 0 to 7, little-endian, in a bytes message.
    pub word_one: u64,
    /// The third word: bytes 8 to 15, little-endian, in a bytes message.
    pub word_two: u64,
}

impl MessageWords {
    /// The three words of a message, in order.
    ///
    /// # Examples
    ///
    /// ```
    /// use byte_sink_contract::{MessageWords, end_of_stream};
    ///
    /// let end = MessageWords::new(end_of_stream(), 0, 0);
    /// assert_eq!(end.word_zero, end_of_stream());
    /// ```
    pub const fn new(word_zero: u64, word_one: u64, word_two: u64) -> Self {
        Self {
            word_zero,
            word_one,
            word_two,
        }
    }
}

impl From<[u64; 3]> for MessageWords {
    fn from([word_zero, word_one, word_two]: [u64; 3]) -> MessageWords {
        MessageWords::new(word_zero, word_one, word_two)
    }
}

impl From<MessageWords> for [u64; 3] {
    fn from(words: MessageWords) -> [u64; 3] {
        [words.word_zero, words.word_one, words.word_two]
    }
}

/// Pack up to [`MAXIMUM_INLINE_BYTES`] bytes into the three words of a `SEND`. Bytes past the
/// sixteenth are **not** silently dropped: the caller chunks, and the returned count says how many
/// were taken, so a caller that ignores it writes a short message, not a silently lost tail. The
/// bytes past the count are zero, as the contract reserves them.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{MAXIMUM_INLINE_BYTES, Message, MessageWords, end_of_stream, pack};
///
/// # fn main() -> Result<(), byte_sink_contract::DecodeError> {
/// let line = b"the quick brown fox\n"; // 20 bytes, so two messages and an end of stream
/// let mut messages = 0;
/// let mut received = [0u8; 32];
/// let mut got = 0;
///
/// let mut rest = &line[..];
/// while !rest.is_empty() {
///     let (words, taken) = pack(rest);
///     messages += 1;
///     rest = &rest[taken..]; // `pack` never drops a tail silently; the count says what it took
///
///     // The other end of the SEND.
///     let mut buf = [0u8; MAXIMUM_INLINE_BYTES];
///     if let Message::Bytes(n) = Message::decode(words, &mut buf)? {
///         received[got..got + n].copy_from_slice(&buf[..n]);
///         got += n;
///     }
/// }
/// let end = MessageWords::new(end_of_stream(), 0, 0);
/// assert_eq!(Message::decode(end, &mut [0u8; MAXIMUM_INLINE_BYTES])?, Message::EndOfStream);
/// assert_eq!(messages, 2); // 16 + 4
/// assert_eq!(&received[..got], line);
/// # Ok(())
/// # }
/// ```
///
/// `pack` is a `const fn`, so a build can pack a fixed message, such as a prompt.
pub const fn pack(bytes: &[u8]) -> (MessageWords, usize) {
    let n = if bytes.len() < MAXIMUM_INLINE_BYTES {
        bytes.len()
    } else {
        MAXIMUM_INLINE_BYTES
    };
    let mut buffer = [0u8; MAXIMUM_INLINE_BYTES];
    let mut index = 0;
    while index < n {
        buffer[index] = bytes[index];
        index += 1;
    }
    // Bytes 0 to 7 are the low half of the little-endian value, bytes 8 to 15 the high half.
    let value = u128::from_le_bytes(buffer);
    (
        MessageWords::new(
            first_word(Operation::BYTES, n as u32),
            value as u64,
            (value >> 64) as u64,
        ),
        n,
    )
}

/// Split `bytes` into the messages that carry them, in order: each full message holds
/// [`MAXIMUM_INLINE_BYTES`] bytes and the last holds the rest. Each item is what [`pack`] returns
/// for the bytes not yet taken. An empty slice gives no message, since a zero-byte write has
/// nothing to say; the end of stream is a message of its own, which the caller sends after the
/// last.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{len, pack_chunks};
///
/// let messages = pack_chunks(b"the quick brown fox\n");
/// assert_eq!(messages.len(), 2);
/// let counts: [usize; 2] = core::array::from_fn({
///     let mut messages = messages.clone();
///     move |_| messages.next().map_or(0, |words| len(words.word_zero))
/// });
/// assert_eq!(counts, [16, 4]);
/// assert_eq!(pack_chunks(b"").next(), None);
/// ```
pub const fn pack_chunks(bytes: &[u8]) -> PackChunks<'_> {
    PackChunks { rest: bytes }
}

/// The messages that carry a run of bytes, in order: the iterator [`pack_chunks`] returns.
#[derive(Debug, Clone)]
pub struct PackChunks<'a> {
    rest: &'a [u8],
}

impl Iterator for PackChunks<'_> {
    type Item = MessageWords;

    fn next(&mut self) -> Option<MessageWords> {
        if self.rest.is_empty() {
            return None;
        }
        let (words, taken) = pack(self.rest);
        self.rest = &self.rest[taken..];
        Some(words)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let count = self.rest.len().div_ceil(MAXIMUM_INLINE_BYTES);
        (count, Some(count))
    }
}

impl ExactSizeIterator for PackChunks<'_> {}

impl core::iter::FusedIterator for PackChunks<'_> {}

/// **Where a bytes message's severity rides**: bits 39:32 of the first word. A log writer shares
/// this framing rather than having its own: a terminal, a pipe and a file read the count through
/// [`len`] and never see these bits. The field is eight bits and holds a [`Severity`]'s wire value,
/// its level plus one: 1 emergency to 8 debug, then 9 trace. 0 means not set, and a sink that cares
/// then infers a level from the stream. [`Message::decode`] refuses a field above 9. A consumer
/// reads these bits only on a bytes message.
pub const SEVERITY_SHIFT: u32 = 32;

/// How alarming a bytes message is: the eight levels of the syslog protocol (Request for Comments
/// 5424) in its order, most alarming first, then [`Severity::Trace`] below [`Severity::Debug`].
/// Each discriminant is the level; the field in the first word holds the level plus one (see
/// [`SEVERITY_SHIFT`]).
///
/// # Examples
///
/// ```
/// use byte_sink_contract::Severity;
///
/// assert_eq!(Severity::Error as u8, 3);
/// assert!(Severity::Emergency < Severity::Trace);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Severity {
    /// The system is unusable. Level 0, wire value 1.
    Emergency = 0,
    /// Action must be taken at once. Level 1, wire value 2.
    Alert = 1,
    /// A critical condition. Level 2, wire value 3.
    Critical = 2,
    /// An error condition. Level 3, wire value 4.
    Error = 3,
    /// A warning condition. Level 4, wire value 5.
    Warning = 4,
    /// A normal but significant condition. Level 5, wire value 6.
    Notice = 5,
    /// An informational message. Level 6, wire value 7.
    Informational = 6,
    /// A debug-level message. Level 7, wire value 8.
    Debug = 7,
    /// Finer than debug, which syslog does not have. Level 8, wire value 9.
    Trace = 8,
}

impl Severity {
    /// Every level, most alarming first.
    const ALL: [Severity; 9] = [
        Severity::Emergency,
        Severity::Alert,
        Severity::Critical,
        Severity::Error,
        Severity::Warning,
        Severity::Notice,
        Severity::Informational,
        Severity::Debug,
        Severity::Trace,
    ];
}

/// **Where a bytes message's body kind rides**: bits 47:40 of the first word. A later structured
/// body arrives as a new kind rather than a new framing; [`Kind::TEXT`] is the only kind today, and
/// [`Message::decode`] refuses a bytes message of any other kind. Bits 55:48 are reserved.
pub const KIND_SHIFT: u32 = 40;

/// A bytes message's body kind, bits 47:40 of its first word. The kinds are associated constants; a
/// number this contract does not define is still a `Kind`, which [`Message::decode`] refuses.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{Kind, kind, pack};
///
/// let (words, _) = pack(b"text");
/// assert_eq!(kind(words.word_zero), Kind::TEXT);
/// assert_eq!(u8::from(Kind::TEXT), 0);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Kind(u8);

impl Kind {
    /// The one body kind that exists: UTF-8 text, which is what every writer already sends, and 0
    /// for the reason [`Operation::BYTES`] is 0: a plain-text message's first word stays its count.
    ///
    /// A message boundary may split a character: [`pack`] cuts at sixteen bytes, so a character of
    /// two to four bytes can straddle two messages. A sink that checks the text checks it across
    /// messages, or not at all.
    #[doc(alias = "KIND_TEXT")]
    pub const TEXT: Kind = Kind(0);
}

impl From<u8> for Kind {
    fn from(number: u8) -> Kind {
        Kind(number)
    }
}

impl From<Kind> for u8 {
    fn from(kind: Kind) -> u8 {
        kind.0
    }
}

impl From<Kind> for u64 {
    fn from(kind: Kind) -> u64 {
        kind.0 as u64
    }
}

/// The severity a bytes message's first word carries, or `None` when the writer did not set one
/// (see [`SEVERITY_SHIFT`]). A field above 9 also reads as `None`; [`Message::decode`] refuses
/// such a message, so a sink that decoded it first meets `None` only for an unset level.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{Severity, pack, severity, with_severity};
///
/// let (words, _) = pack(b"disk full\n");
/// assert_eq!(severity(words.word_zero), None);
/// assert_eq!(severity(with_severity(words.word_zero, Severity::Error)), Some(Severity::Error));
/// ```
pub const fn severity(word_zero: u64) -> Option<Severity> {
    let field = ((word_zero >> SEVERITY_SHIFT) & 0xff) as usize;
    if field == 0 || field > Severity::ALL.len() {
        None
    } else {
        Some(Severity::ALL[field - 1])
    }
}

/// `word_zero` with its severity set to `level`. A severity belongs on a bytes message only: set on
/// an end of stream's first word, it makes a message that [`Message::decode`] refuses.
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{Severity, len, pack, severity, with_severity};
///
/// let (words, _) = pack(b"debug line\n");
/// let marked = with_severity(words.word_zero, Severity::Debug);
/// assert_eq!(marked >> 32, 8); // debug is 8 on the wire
/// assert_eq!(severity(marked), Some(Severity::Debug));
/// assert_eq!(len(marked), 11); // the count is untouched
/// ```
pub const fn with_severity(word_zero: u64, level: Severity) -> u64 {
    (word_zero & !(0xff << SEVERITY_SHIFT)) | (((level as u64) + 1) << SEVERITY_SHIFT)
}

/// The body kind a bytes message's first word carries (see [`KIND_SHIFT`]).
///
/// # Examples
///
/// ```
/// let (words, _) = byte_sink_contract::pack(b"text");
/// assert_eq!(byte_sink_contract::kind(words.word_zero), byte_sink_contract::Kind::TEXT);
/// ```
pub const fn kind(word_zero: u64) -> Kind {
    Kind(((word_zero >> KIND_SHIFT) & 0xff) as u8)
}

/// What one received message was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Message {
    /// [`Operation::BYTES`]: this many bytes were written into the caller's buffer, 0 to
    /// [`MAXIMUM_INLINE_BYTES`].
    Bytes(usize),
    /// [`Operation::END_OF_STREAM`]: the writer is finished. Only the exact message
    /// `(end_of_stream(), 0, 0)` decodes as this.
    #[doc(alias = "eof")]
    EndOfStream,
}

impl Message {
    /// Decode a received message, writing a bytes message's bytes into `out`, or say why the
    /// message is refused.
    ///
    /// A sink refuses rather than guessing, and refusing loudly is the point: a length larger than
    /// the message can hold is the shape of a confused or hostile writer, and the read it would
    /// authorize is a read past the end of a buffer. A kind this decoder does not know would print
    /// as text if it were not refused, and a reserved bit a sink accepted could never carry a
    /// meaning later.
    ///
    /// # Errors
    ///
    /// The first check the message fails, in this order: [`DecodeError::UnknownOperation`] for an
    /// opcode this contract does not define. For a bytes message, [`DecodeError::CountPastMessage`]
    /// for a count past [`MAXIMUM_INLINE_BYTES`], [`DecodeError::ReservedBitsSet`] for a bit set
    /// in bits 55:48, [`DecodeError::UnknownKind`] for a kind other than [`Kind::TEXT`],
    /// [`DecodeError::SeverityPastTrace`] for a severity field above 9, and
    /// [`DecodeError::BytesPastCount`] for a non-zero byte past the count. For an end of stream,
    /// [`DecodeError::ReservedBitsSet`] for any bit set below the opcode or in either reserved word.
    /// `out` is left untouched by a refusal.
    ///
    /// # Examples
    ///
    /// With [`Operation::BYTES`] the first word is the byte count, and a length the message cannot
    /// hold is refused rather than obeyed:
    ///
    /// ```
    /// use byte_sink_contract::{
    ///     DecodeError, MAXIMUM_INLINE_BYTES, Message, MessageWords, Operation, first_word, len, operation, pack,
    /// };
    ///
    /// let (words, _) = pack(b"hi");
    /// assert_eq!(words.word_zero, 2); // the whole word, not just its low bits
    /// assert_eq!(operation(words.word_zero), Operation::BYTES);
    /// assert_eq!(len(words.word_zero), 2);
    ///
    /// // A writer claiming more bytes than three words can carry is refused, not obeyed.
    /// let lying = first_word(Operation::BYTES, MAXIMUM_INLINE_BYTES as u32 + 1);
    /// assert!(matches!(
    ///     Message::decode(MessageWords::new(lying, 0, 0), &mut [0u8; MAXIMUM_INLINE_BYTES]),
    ///     Err(DecodeError::CountPastMessage { count: 17, .. }),
    /// ));
    /// ```
    ///
    /// An end of stream is the one exact message `(end_of_stream(), 0, 0)`. Its two reserved words
    /// carry nothing, and a writer that puts something in them is refused:
    ///
    /// ```
    /// use byte_sink_contract::{DecodeError, MAXIMUM_INLINE_BYTES, Message, MessageWords, end_of_stream};
    ///
    /// let mut buf = [0u8; MAXIMUM_INLINE_BYTES];
    /// assert_eq!(Message::decode(MessageWords::new(end_of_stream(), 0, 0), &mut buf), Ok(Message::EndOfStream));
    /// // A status in a reserved word:
    /// assert!(matches!(
    ///     Message::decode(MessageWords::new(end_of_stream(), 0, 2), &mut buf),
    ///     Err(DecodeError::ReservedBitsSet { .. }),
    /// ));
    /// ```
    ///
    /// `decode` is a `const fn`.
    pub const fn decode(
        words: MessageWords,
        out: &mut [u8; MAXIMUM_INLINE_BYTES],
    ) -> Result<Message, DecodeError> {
        let MessageWords {
            word_zero,
            word_one,
            word_two,
        } = words;
        let operation = operation(word_zero);
        if operation.0 == Operation::BYTES.0 {
            // Compared as `u64`, so a target whose `usize` is narrower cannot truncate the count.
            let count = word_zero & 0xffff_ffff;
            if count > MAXIMUM_INLINE_BYTES as u64 {
                return Err(DecodeError::CountPastMessage {
                    count: count as u32,
                });
            }
            if word_zero & RESERVED_FIRST_WORD_BITS != 0 {
                return Err(DecodeError::ReservedBitsSet { word: 0 });
            }
            let kind = kind(word_zero);
            if kind.0 != Kind::TEXT.0 {
                return Err(DecodeError::UnknownKind { kind });
            }
            let field = ((word_zero >> SEVERITY_SHIFT) & 0xff) as u8;
            if field as usize > Severity::ALL.len() {
                return Err(DecodeError::SeverityPastTrace { field });
            }
            // The second word is bytes 0 to 7 and the third bytes 8 to 15, little-endian.
            let value = (word_one as u128) | ((word_two as u128) << 64);
            if count < MAXIMUM_INLINE_BYTES as u64 && value >> (count * 8) != 0 {
                return Err(DecodeError::BytesPastCount {
                    count: count as u32,
                });
            }
            let (low, high) = out.split_at_mut(8);
            low.copy_from_slice(&word_one.to_le_bytes());
            high.copy_from_slice(&word_two.to_le_bytes());
            Ok(Message::Bytes(count as usize))
        } else if operation.0 == Operation::END_OF_STREAM.0 {
            if word_zero != end_of_stream() {
                return Err(DecodeError::ReservedBitsSet { word: 0 });
            }
            if word_one != 0 {
                return Err(DecodeError::ReservedBitsSet { word: 1 });
            }
            if word_two != 0 {
                return Err(DecodeError::ReservedBitsSet { word: 2 });
            }
            Ok(Message::EndOfStream)
        } else {
            Err(DecodeError::UnknownOperation { operation })
        }
    }
}

/// Why [`Message::decode`] refused a message. Each variant is its own cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DecodeError {
    /// The opcode is one this contract does not define.
    #[non_exhaustive]
    UnknownOperation {
        /// The opcode the first word carries.
        operation: Operation,
    },
    /// A bytes message counts more bytes than a message holds, [`MAXIMUM_INLINE_BYTES`].
    #[non_exhaustive]
    CountPastMessage {
        /// The count the first word carries.
        count: u32,
    },
    /// A bit the contract reserves is set: bits 55:48 of a bytes message's first word, or, in an
    /// end of stream, any bit of the first word below the opcode or of either reserved word.
    #[non_exhaustive]
    ReservedBitsSet {
        /// Which word holds the bit: 0 for the first, 1 for the second, 2 for the third.
        word: u8,
    },
    /// A bytes message's body kind is not [`Kind::TEXT`].
    #[non_exhaustive]
    UnknownKind {
        /// The kind the first word carries.
        kind: Kind,
    },
    /// A bytes message's severity field is above 9, the wire value of [`Severity::Trace`].
    #[non_exhaustive]
    SeverityPastTrace {
        /// The field the first word carries.
        field: u8,
    },
    /// A bytes message has a non-zero byte past its count. The contract reserves those bytes.
    #[non_exhaustive]
    BytesPastCount {
        /// The count the first word carries.
        count: u32,
    },
}

impl core::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            DecodeError::UnknownOperation { operation } => {
                write!(f, "the message's opcode {} is not defined", operation.0)
            }
            DecodeError::CountPastMessage { count } => write!(
                f,
                "the message counts {count} bytes, more than the {MAXIMUM_INLINE_BYTES} it holds"
            ),
            DecodeError::ReservedBitsSet { word } => {
                write!(f, "the message sets a reserved bit in word {word}")
            }
            DecodeError::UnknownKind { kind } => {
                write!(f, "the message's body kind {} is not defined", kind.0)
            }
            DecodeError::SeverityPastTrace { field } => {
                write!(f, "the message's severity field {field} is above 9")
            }
            DecodeError::BytesPastCount { count } => write!(
                f,
                "the message has a non-zero byte past its count of {count}"
            ),
        }
    }
}

impl core::error::Error for DecodeError {}

/// Why a `SEND` to a sink failed. See the module note: this is the one thing the contract must
/// tell a writer, and the two failures are not the same fact.
///
/// **A writer ignores [`SendError::NoSink`] and keeps running**: the bytes go nowhere, and that is
/// correct. A writer that passes every error up with `?` ends on a missing sink, which the contract
/// rules out; it matches `NoSink` first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SendError {
    /// **There was a sink and it is destroyed.** Stop writing; end the program.
    Gone,
    /// **There is no sink and there never was one.** Keep running; the bytes go nowhere.
    NoSink,
}

impl core::fmt::Display for SendError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            SendError::Gone => "the sink is destroyed",
            SendError::NoSink => "the program has no sink",
        })
    }
}

impl core::error::Error for SendError {}

/// Classify a `SEND`'s return value: `Ok` when the bytes are at the sink.
///
/// Every refusal other than [`GONE`] is [`SendError::NoSink`], and that is deliberate rather than
/// lazy. An empty slot, a slot holding a capability to a memory page (`PageFrame`) instead of a
/// rendezvous, and an endpoint held without the write right are all the same fact from the writer's side: *this program was not given a working
/// output destination*, which is a wiring error its parent made and which the program has no
/// channel to report on, its only channel being the broken one. The conservative reading keeps it
/// running; the alternative kills a program because its spawner was careless.
///
/// # Errors
///
/// [`SendError::Gone`] for [`GONE`], and [`SendError::NoSink`] for every other negative return.
/// A writer ignores `NoSink` (see [`SendError`]).
///
/// # Examples
///
/// ```
/// use byte_sink_contract::{GONE, SendError, classify};
///
/// assert_eq!(classify(0), Ok(()));
/// assert_eq!(classify(GONE), Err(SendError::Gone)); // end the program
/// assert_eq!(classify(-2), Err(SendError::NoSink)); // keep running; the bytes go nowhere
/// ```
pub const fn classify(returned: i64) -> Result<(), SendError> {
    if returned >= 0 {
        Ok(())
    } else if returned == GONE {
        Err(SendError::Gone)
    } else {
        Err(SendError::NoSink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(words: MessageWords) -> Result<Message, DecodeError> {
        Message::decode(words, &mut [0u8; MAXIMUM_INLINE_BYTES])
    }

    /// A round trip through the wire words, at the boundaries that matter: a message that fills
    /// both words, one that fills neither, and one that straddles them.
    #[test]
    fn bytes_survive_the_wire_words() {
        for n in 0..=MAXIMUM_INLINE_BYTES {
            let src: [u8; MAXIMUM_INLINE_BYTES] =
                core::array::from_fn(|i| (i as u8).wrapping_mul(37) ^ 0x5a);
            let (words, taken) = pack(&src[..n]);
            assert_eq!(taken, n);
            let mut out = [0u8; MAXIMUM_INLINE_BYTES];
            assert_eq!(Message::decode(words, &mut out), Ok(Message::Bytes(n)));
            assert_eq!(&out[..n], &src[..n]);
        }
    }

    /// The wire is fixed: the packed words of a known input are the values every sink already
    /// decodes, and the opcode and end of stream occupy the bits they always did.
    #[test]
    fn the_packed_words_of_a_known_input_are_the_wire_values() {
        let (words, taken) = pack(b"0123456789abcdefXYZ");
        assert_eq!(taken, 16);
        assert_eq!(
            words,
            MessageWords::new(16, 0x3736_3534_3332_3130, 0x6665_6463_6261_3938)
        );
        assert_eq!(first_word(Operation::BYTES, 4), 4);
        assert_eq!(end_of_stream(), 1 << 56);
        assert_eq!(
            first_word(Operation::from(0xff), u32::MAX),
            0xff00_0000_ffff_ffff
        );
        assert_eq!(operation(0xab00_0000_0000_0001), Operation::from(0xab));
        assert_eq!(VERSION, 0x0001_0000);
        assert_eq!(INTERFACE_ID, 6);
    }

    /// The newtypes convert to and from their numbers without changing them.
    #[test]
    fn the_newtypes_and_the_words_convert_both_ways() {
        for number in [0u8, 1, 2, 0x80, 0xff] {
            assert_eq!(u8::from(Operation::from(number)), number);
            assert_eq!(u64::from(Operation::from(number)), number as u64);
            assert_eq!(u8::from(Kind::from(number)), number);
            assert_eq!(u64::from(Kind::from(number)), number as u64);
        }
        assert_eq!(u8::from(Operation::END_OF_STREAM), 1);
        let words = MessageWords::new(1, 2, 3);
        assert_eq!(<[u64; 3]>::from(words), [1, 2, 3]);
        assert_eq!(MessageWords::from([1, 2, 3]), words);
    }

    /// A caller handing over more than one message holds gets a full message and an honest count,
    /// not a truncated write it cannot detect.
    #[test]
    fn pack_takes_a_full_message_and_says_so() {
        let src = [7u8; 40];
        let (MessageWords { word_zero, .. }, taken) = pack(&src);
        assert_eq!(taken, MAXIMUM_INLINE_BYTES);
        assert_eq!(len(word_zero), MAXIMUM_INLINE_BYTES);
    }

    /// `pack_chunks` gives the messages a hand-written `pack` loop gives, the right number of them,
    /// and nothing after the last.
    #[test]
    fn pack_chunks_matches_a_pack_loop_at_every_length() {
        let source: [u8; 3 * MAXIMUM_INLINE_BYTES + 1] =
            core::array::from_fn(|i| (i as u8).wrapping_mul(29) ^ 0x3c);
        for length in 0..=source.len() {
            let mut chunks = pack_chunks(&source[..length]);
            let expected = length.div_ceil(MAXIMUM_INLINE_BYTES);
            assert_eq!(chunks.size_hint(), (expected, Some(expected)));
            let mut rest = &source[..length];
            let mut seen = 0;
            while !rest.is_empty() {
                let (words, taken) = pack(rest);
                rest = &rest[taken..];
                assert_eq!(chunks.next(), Some(words), "length {length}");
                seen += 1;
                assert_eq!(chunks.len(), expected - seen);
            }
            assert_eq!(chunks.next(), None);
            assert_eq!(chunks.next(), None);
        }
    }

    /// `pack` and `decode` run at compile time, and agree with their run-time answers.
    #[test]
    fn pack_and_decode_run_in_a_constant() {
        const PACKED: (MessageWords, usize) = pack(b"0123456789abcdefXYZ");
        const DECODED: ([u8; MAXIMUM_INLINE_BYTES], Result<Message, DecodeError>) = {
            let mut out = [0u8; MAXIMUM_INLINE_BYTES];
            let message = Message::decode(PACKED.0, &mut out);
            (out, message)
        };
        assert_eq!(PACKED, pack(b"0123456789abcdefXYZ"));
        assert_eq!(DECODED, (*b"0123456789abcdef", Ok(Message::Bytes(16))));
    }

    /// With [`Operation::BYTES`] at zero, and no kind or severity set, a bytes message's first word
    /// equals its byte count.
    #[test]
    fn a_bytes_messages_first_word_is_its_length() {
        let (MessageWords { word_zero, .. }, _) = pack(b"abcd");
        assert_eq!(word_zero, 4);
    }

    /// The severity bits ride beside the count without disturbing it: every sink that reads only
    /// [`len`] and [`operation`] (a terminal, a pipe, a file) decodes a severity-carrying message
    /// exactly as it decoded one without, and a writer that never set a level reads as "not set",
    /// never as emergency.
    #[test]
    fn severity_rides_beside_the_count_and_unset_is_not_emergency() {
        let (words, _) = pack(b"disk full");
        assert_eq!(severity(words.word_zero), None);
        let marked = with_severity(words.word_zero, Severity::Error);
        assert_eq!(severity(marked), Some(Severity::Error));
        assert_eq!(len(marked), 9);
        assert_eq!(operation(marked), Operation::BYTES);
        assert_eq!(kind(marked), Kind::TEXT);
        let mut out = [0u8; MAXIMUM_INLINE_BYTES];
        assert_eq!(
            Message::decode(
                MessageWords::new(marked, words.word_one, words.word_two),
                &mut out
            ),
            Ok(Message::Bytes(9))
        );
        assert_eq!(&out[..9], b"disk full");
        assert_eq!(
            severity(with_severity(words.word_zero, Severity::Emergency)),
            Some(Severity::Emergency)
        );
        assert_eq!(severity(words.word_zero | (10 << SEVERITY_SHIFT)), None);
    }

    /// The severity field is frozen: each level has the wire value its syslog level plus one
    /// gives, trace is 9 below debug's 8, and every level reads back as itself.
    #[test]
    fn each_severity_has_its_wire_value_and_reads_back() {
        let expected = [
            (Severity::Emergency, 1),
            (Severity::Alert, 2),
            (Severity::Critical, 3),
            (Severity::Error, 4),
            (Severity::Warning, 5),
            (Severity::Notice, 6),
            (Severity::Informational, 7),
            (Severity::Debug, 8),
            (Severity::Trace, 9),
        ];
        for (level, wire) in expected {
            let word_zero = with_severity(0, level);
            assert_eq!(word_zero >> SEVERITY_SHIFT, wire);
            assert_eq!(severity(word_zero), Some(level));
            assert_eq!(
                decode(MessageWords::new(word_zero, 0, 0)),
                Ok(Message::Bytes(0))
            );
        }
        for field in 10..=0xffu64 {
            assert_eq!(severity(field << SEVERITY_SHIFT), None, "field {field}");
        }
    }

    /// An end of stream is distinguishable from every byte count, including zero, which is the
    /// property that lets one word carry both.
    #[test]
    fn end_of_stream_is_not_a_byte_count() {
        assert_eq!(
            decode(MessageWords::new(end_of_stream(), 0, 0)),
            Ok(Message::EndOfStream)
        );
        let (words, _) = pack(&[]);
        assert_eq!(decode(words), Ok(Message::Bytes(0)));
        assert_ne!(end_of_stream(), words.word_zero);
    }

    /// A length past what a message can hold, and an opcode nobody defined, are refused rather than
    /// clamped. Clamping a length would turn a hostile writer's message into a plausible one.
    #[test]
    fn a_malformed_message_is_refused_not_repaired() {
        assert_eq!(
            decode(MessageWords::new(first_word(Operation::BYTES, 17), 0, 0)),
            Err(DecodeError::CountPastMessage { count: 17 }),
            "a byte count past MAXIMUM_INLINE_BYTES must not be clamped",
        );
        assert_eq!(
            decode(MessageWords::new(
                first_word(Operation::BYTES, u32::MAX),
                0,
                0
            )),
            Err(DecodeError::CountPastMessage { count: u32::MAX }),
        );
        assert_eq!(
            decode(MessageWords::new(first_word(Operation::from(9), 4), 0, 0)),
            Err(DecodeError::UnknownOperation {
                operation: Operation::from(9)
            })
        );
    }

    /// Every bit of 55:48 is refused on a bytes message, alone and beside a valid count.
    #[test]
    fn a_bytes_message_with_a_reserved_first_word_bit_is_refused() {
        for bit in 48..56 {
            assert_eq!(
                decode(MessageWords::new(1 << bit, 0, 0)),
                Err(DecodeError::ReservedBitsSet { word: 0 }),
                "bit {bit}",
            );
            assert_eq!(
                decode(MessageWords::new((1 << bit) | 3, 0x61_6263, 0)),
                Err(DecodeError::ReservedBitsSet { word: 0 }),
                "bit {bit} beside a count",
            );
        }
        assert_eq!(
            decode(MessageWords::new(0xff << 40, 0, 0)),
            Err(DecodeError::UnknownKind {
                kind: Kind::from(0xff)
            })
        );
    }

    /// A severity field of 10 to 255 is refused, and 9, trace, is the last one taken.
    #[test]
    fn a_severity_past_trace_is_refused() {
        assert_eq!(
            decode(MessageWords::new(9 << SEVERITY_SHIFT, 0, 0)),
            Ok(Message::Bytes(0))
        );
        for field in 10..=0xffu8 {
            assert_eq!(
                decode(MessageWords::new((field as u64) << SEVERITY_SHIFT, 0, 0)),
                Err(DecodeError::SeverityPastTrace { field }),
            );
        }
    }

    /// A non-zero byte past the count is refused at every count and every byte position past it,
    /// and a byte at the last position the count covers is taken.
    #[test]
    fn a_byte_past_the_count_is_refused() {
        for count in 0..MAXIMUM_INLINE_BYTES {
            for position in 0..MAXIMUM_INLINE_BYTES {
                let value = 0x80u128 << (position * 8);
                let words = MessageWords::new(count as u64, value as u64, (value >> 64) as u64);
                let expected = if position < count {
                    Ok(Message::Bytes(count))
                } else {
                    Err(DecodeError::BytesPastCount {
                        count: count as u32,
                    })
                };
                assert_eq!(
                    decode(words),
                    expected,
                    "count {count}, position {position}"
                );
            }
        }
        assert_eq!(
            decode(MessageWords::new(16, u64::MAX, u64::MAX)),
            Ok(Message::Bytes(16))
        );
    }

    /// A refusal leaves the caller's buffer as it was.
    #[test]
    fn a_refusal_leaves_the_buffer_untouched() {
        let mut out = [0xeeu8; MAXIMUM_INLINE_BYTES];
        assert!(Message::decode(MessageWords::new(2, 0xffff_ffff, 0), &mut out).is_err());
        assert_eq!(out, [0xee; MAXIMUM_INLINE_BYTES]);
    }

    /// An end-of-stream message with a bit set in either reserved word, or anywhere in the first
    /// word below the opcode, is refused rather than read as an end: a sink that took it as one
    /// would accept a meaning in words the contract reserves.
    #[test]
    fn an_end_of_stream_with_a_non_zero_reserved_bit_is_refused() {
        for bit in 0..64 {
            assert_eq!(
                decode(MessageWords::new(end_of_stream(), 1 << bit, 0)),
                Err(DecodeError::ReservedBitsSet { word: 1 }),
                "second word, bit {bit}",
            );
            assert_eq!(
                decode(MessageWords::new(end_of_stream(), 0, 1 << bit)),
                Err(DecodeError::ReservedBitsSet { word: 2 }),
                "third word, bit {bit}",
            );
        }
        for bit in 0..OPERATION_SHIFT {
            assert_eq!(
                decode(MessageWords::new(end_of_stream() | (1 << bit), 0, 0)),
                Err(DecodeError::ReservedBitsSet { word: 0 }),
                "first word, bit {bit}",
            );
        }
        assert_eq!(
            decode(MessageWords::new(end_of_stream(), 0, 0)),
            Ok(Message::EndOfStream)
        );
    }

    /// Each refusal says what it refused.
    #[test]
    fn each_refusal_displays_its_cause() {
        extern crate std;
        use std::string::ToString;
        let cases = [
            (
                DecodeError::UnknownOperation {
                    operation: Operation::from(9),
                },
                "the message's opcode 9 is not defined",
            ),
            (
                DecodeError::CountPastMessage { count: 17 },
                "the message counts 17 bytes, more than the 16 it holds",
            ),
            (
                DecodeError::ReservedBitsSet { word: 2 },
                "the message sets a reserved bit in word 2",
            ),
            (
                DecodeError::UnknownKind {
                    kind: Kind::from(3),
                },
                "the message's body kind 3 is not defined",
            ),
            (
                DecodeError::SeverityPastTrace { field: 10 },
                "the message's severity field 10 is above 9",
            ),
            (
                DecodeError::BytesPastCount { count: 4 },
                "the message has a non-zero byte past its count of 4",
            ),
        ];
        for (error, text) in cases {
            assert_eq!(error.to_string(), text);
        }
        assert_eq!(SendError::Gone.to_string(), "the sink is destroyed");
        assert_eq!(SendError::NoSink.to_string(), "the program has no sink");
    }

    /// The distinction the whole contract exists to carry. `Gone` must not be reachable from any
    /// other refusal, because a writer turns it into "end this program".
    #[test]
    fn gone_is_distinguishable_from_never_had_one() {
        assert_eq!(classify(0), Ok(()));
        assert_eq!(classify(16), Ok(()));
        assert_eq!(classify(GONE), Err(SendError::Gone));
        for other in [-1i64, -2, -3, -4, -5, -6, -7, -8, -9, -10, -12, -99] {
            assert_eq!(
                classify(other),
                Err(SendError::NoSink),
                "error {other} must not be read as a dead sink; only {GONE} is",
            );
        }
    }

    /// Setting a level replaces the one already there rather than merging with it, and leaves the
    /// count and the kind alone.
    #[test]
    fn a_severity_set_twice_is_the_second_and_the_neighbors_are_untouched() {
        let word_zero = with_severity((0x2a << KIND_SHIFT) | 9, Severity::Notice);
        assert_eq!(severity(word_zero), Some(Severity::Notice));
        let again = with_severity(word_zero, Severity::Critical);
        assert_eq!(severity(again), Some(Severity::Critical), "not merged");
        assert_eq!(kind(again), Kind::from(0x2a));
        assert_eq!(len(again), 9);
    }

    /// The body kind is its own byte, between the reserved bits above it and the severity below
    /// it: neither neighbor leaks in, and it reads back whole.
    #[test]
    fn the_kind_is_read_from_its_own_byte() {
        assert_eq!(kind(0), Kind::TEXT);
        assert_eq!(kind(0xff << KIND_SHIFT), Kind::from(0xff));
        assert_eq!(kind(3 << KIND_SHIFT), Kind::from(3));
        assert_eq!(kind((5 << SEVERITY_SHIFT) | 17), Kind::TEXT);
        assert_eq!(
            kind(0xaa << (KIND_SHIFT + 8)),
            Kind::TEXT,
            "bits above the kind byte are not it"
        );
    }

    /// A bytes message of a body kind this contract does not define is refused, so a future
    /// structured body never prints as text through a decoder that predates it.
    #[test]
    fn a_bytes_message_of_another_kind_is_refused() {
        let (words, _) = pack(b"text");
        assert_eq!(decode(words), Ok(Message::Bytes(4)));
        let other = MessageWords::new(
            words.word_zero | (1 << KIND_SHIFT),
            words.word_one,
            words.word_two,
        );
        assert_eq!(
            decode(other),
            Err(DecodeError::UnknownKind {
                kind: Kind::from(1)
            })
        );
        // The severity beside the kind does not move the line between the two.
        let marked = MessageWords::new(
            with_severity(words.word_zero, Severity::Critical),
            words.word_one,
            words.word_two,
        );
        assert_eq!(decode(marked), Ok(Message::Bytes(4)));
    }
}

#[cfg(kani)]
mod verification;
