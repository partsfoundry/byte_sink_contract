//! **Machine-checked proofs (Kani) of the byte-sink framing**: the decoder is total, and the
//! properties a sink implementer relies on hold for every input, not the sampled ones the unit
//! tests pin. Behind `#[cfg(kani)]`, so only `cargo kani` compiles them.

use super::*;

/// The three words of a bytes message whose first word passes every check but the one a harness
/// is about: opcode [`Operation::BYTES`], a count of at most sixteen and a symbolic rest.
fn any_bytes_first_word() -> u64 {
    let word_zero: u64 = kani::any();
    kani::assume(operation(word_zero).0 == Operation::BYTES.0);
    kani::assume(len(word_zero) <= MAXIMUM_INLINE_BYTES);
    word_zero
}

/// Falsification: replayable `falsifications/verification.any_prefix_survives_pack_then_decode.patch`
/// **Any prefix of up to sixteen symbolic bytes survives `pack` then `decode`**, with `taken`
/// equal to its length. A concrete loop over the seventeen lengths, since a symbolic length does
/// not finish.
#[kani::proof]
#[kani::unwind(18)]
fn any_prefix_survives_pack_then_decode() {
    let src: [u8; MAXIMUM_INLINE_BYTES] = kani::any();
    let mut n = 0;
    while n <= MAXIMUM_INLINE_BYTES {
        let (words, taken) = pack(&src[..n]);
        assert_eq!(taken, n);
        let mut out = [0u8; MAXIMUM_INLINE_BYTES];
        assert_eq!(Message::decode(words, &mut out), Ok(Message::Bytes(n)));
        assert_eq!(out[..n], src[..n]);
        n += 1;
    }
}

/// Falsification: replayable `falsifications/verification.decode_never_answers_more_than_a_message_holds.patch`
/// **`decode` never answers more bytes than a message holds**, for any three words.
#[kani::proof]
fn decode_never_answers_more_than_a_message_holds() {
    let words = MessageWords::new(kani::any(), kani::any(), kani::any());
    let mut out = [0u8; MAXIMUM_INLINE_BYTES];
    if let Ok(Message::Bytes(n)) = Message::decode(words, &mut out) {
        assert!(n <= MAXIMUM_INLINE_BYTES);
    }
}

/// Falsification: replayable `falsifications/verification.severity_reads_back_and_leaves_the_rest.patch`
/// **`with_severity` then `severity` reads back the level**, and leaves the count, the opcode and
/// the kind of any first word unchanged.
#[kani::proof]
fn severity_reads_back_and_leaves_the_rest() {
    let word_zero: u64 = kani::any();
    let index: usize = kani::any();
    kani::assume(index < Severity::ALL.len());
    let level = Severity::ALL[index];
    let marked = with_severity(word_zero, level);
    assert_eq!(severity(marked), Some(level));
    assert_eq!(len(marked), len(word_zero));
    assert_eq!(operation(marked), operation(word_zero));
    assert_eq!(kind(marked), kind(word_zero));
}

/// Falsification: replayable `falsifications/verification.classify_separates_the_three_outcomes.patch`
/// **`classify` is `Gone` exactly for [`GONE`] and `Ok` exactly for a non-negative return.**
#[kani::proof]
fn classify_separates_the_three_outcomes() {
    let returned: i64 = kani::any();
    assert_eq!(classify(returned).is_ok(), returned >= 0);
    assert_eq!(classify(returned) == Err(SendError::Gone), returned == GONE);
}

/// Falsification: replayable `falsifications/verification.an_end_of_stream_decodes_exactly_from_its_one_message.patch`
/// **An end of stream decodes from exactly one message**: over every three words,
/// [`Message::decode`] answers [`Message::EndOfStream`] if and only if they are
/// `(end_of_stream(), 0, 0)`.
#[kani::proof]
fn an_end_of_stream_decodes_exactly_from_its_one_message() {
    let word_zero: u64 = kani::any();
    let word_one: u64 = kani::any();
    let word_two: u64 = kani::any();
    let mut out = [0u8; MAXIMUM_INLINE_BYTES];
    let decoded = Message::decode(MessageWords::new(word_zero, word_one, word_two), &mut out);
    assert_eq!(
        decoded == Ok(Message::EndOfStream),
        (word_zero, word_one, word_two) == (end_of_stream(), 0, 0)
    );
}

/// Falsification: replayable `falsifications/verification.end_of_stream_is_no_bytes_message.patch`
/// **An end-of-stream first word equals no bytes message of any length.**
#[kani::proof]
fn end_of_stream_is_no_bytes_message() {
    let n: u32 = kani::any();
    kani::assume(n <= MAXIMUM_INLINE_BYTES as u32);
    assert_ne!(end_of_stream(), first_word(Operation::BYTES, n));
}

/// Falsification: replayable `falsifications/verification.decode_refuses_every_reserved_first_word_bit.patch`
/// **A bytes message with any of bits 55:48 set is refused for that reason**, whatever its kind,
/// severity and bytes.
#[kani::proof]
fn decode_refuses_every_reserved_first_word_bit() {
    let word_zero = any_bytes_first_word();
    kani::assume(word_zero & RESERVED_FIRST_WORD_BITS != 0);
    let words = MessageWords::new(word_zero, kani::any(), kani::any());
    let mut out = [0u8; MAXIMUM_INLINE_BYTES];
    assert_eq!(
        Message::decode(words, &mut out),
        Err(DecodeError::ReservedBitsSet { word: 0 })
    );
}

/// Falsification: replayable `falsifications/verification.decode_refuses_a_severity_past_debug.patch`
/// **A text message whose severity field is above 8 is refused for that reason**, and one whose
/// field is 8 or below is not refused for its severity.
#[kani::proof]
fn decode_refuses_a_severity_past_debug() {
    let word_zero = any_bytes_first_word();
    kani::assume(word_zero & RESERVED_FIRST_WORD_BITS == 0);
    kani::assume(kind(word_zero).0 == Kind::TEXT.0);
    let field = ((word_zero >> SEVERITY_SHIFT) & 0xff) as u8;
    let words = MessageWords::new(word_zero, kani::any(), kani::any());
    let mut out = [0u8; MAXIMUM_INLINE_BYTES];
    let decoded = Message::decode(words, &mut out);
    assert_eq!(
        decoded == Err(DecodeError::SeverityPastDebug { field }),
        field > 8
    );
}

/// Falsification: replayable `falsifications/verification.decode_takes_a_text_message_only_with_no_byte_past_its_count.patch`
/// **A text message is taken if and only if every byte past its count is zero**, and a refused one
/// names its count.
#[kani::proof]
fn decode_takes_a_text_message_only_with_no_byte_past_its_count() {
    let count: u32 = kani::any();
    kani::assume(count as usize <= MAXIMUM_INLINE_BYTES);
    let (word_one, word_two): (u64, u64) = kani::any();
    let value = (word_one as u128) | ((word_two as u128) << 64);
    let past_is_zero = count as usize == MAXIMUM_INLINE_BYTES || value >> (count * 8) == 0;
    let mut out = [0u8; MAXIMUM_INLINE_BYTES];
    let decoded = Message::decode(
        MessageWords::new(first_word(Operation::BYTES, count), word_one, word_two),
        &mut out,
    );
    if past_is_zero {
        assert_eq!(decoded, Ok(Message::Bytes(count as usize)));
    } else {
        assert_eq!(decoded, Err(DecodeError::BytesPastCount { count }));
    }
}
