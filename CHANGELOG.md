# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## Unreleased

- First version.
- `VERSION` is `1 << 16`: the breaking part in the high 16 bits and the additions part in the low
  16. Its documentation lists what it covers, and says that a new opcode, kind or reserved-bit
  meaning raises the breaking part, since a sink refuses what it does not know.
- `Message::decode` replaces `unpack` and returns `Result<Message, DecodeError>`. `DecodeError` names
  each cause, and `Message::Malformed` goes. The decoder now also refuses a bit set in 55:48, a
  severity field above 9 and a non-zero byte past the count, which the contract reserves.
- The opcodes are `Operation::BYTES` and `Operation::END_OF_STREAM`, and the body kind is
  `Kind::TEXT`: newtypes over `u8`, so a `match` needs no number. `first_word` takes an `Operation`,
  and `operation` and `kind` return one.
- `Severity` is an enum of nine levels, the eight syslog levels and then `Trace`. `with_severity`
  takes one and no longer clamps; `severity` returns `Option<Severity>`. The field is eight bits and
  holds the level plus one.
- `classify` returns `Result<(), SendError>`, with `Gone` and `NoSink`, and `Sent` goes.
- `MessageWords` converts to and from `[u64; 3]`.
- `pack_chunks` splits a run of bytes into the messages that carry it, as an exact-size iterator
  (`PackChunks`), so a writer no longer writes the `pack` loop by hand.
- `pack` and `Message::decode` are `const fn`, so a build can pack a fixed message.
- `MessageWords` and `Message` derive `Hash`.
- Every public function has an example, the crate page has one, and the README's examples run as
  doctests.
- The documentation describes the foreign names it uses and states the property of a zero opcode
  rather than its history. It says a severity on an end of stream makes a refused message, that a
  message boundary may split a character, and why `decode` fills a buffer. It names
  `file_system_contract` by its crate name.
- The package carries only the sources, the falsification patches, the README, the changelog and
  the licenses, and names its documentation.

## BUGS

- The template's lag check guards the CI pin, not this file; a change that matters to a user of
  the crate belongs in a release line here.
