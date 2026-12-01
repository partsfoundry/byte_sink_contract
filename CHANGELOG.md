# Changelog

Dates are UTC. One line per release, what changed and why, so a reader of the diff has the
sentence beside it.

## Unreleased

- First version.
- `pack_chunks` splits a run of bytes into the messages that carry it, as an exact-size iterator
  (`PackChunks`), so a writer no longer writes the `pack` loop by hand.
- `pack` and `unpack` are `const fn`, so a build can pack a fixed message.
- `MessageWords`, `Message` and `Sent` derive `Hash`.
- Every public function has an example, the crate page has one, and the README's examples run as
  doctests.
- The documentation describes the foreign names it uses and states the property of a zero opcode
  rather than its history. It says a severity on an end of stream makes a refused message, that a
  message boundary may split a character, and why `unpack` fills a buffer. It names
  `file_system_contract` by its crate name.
- The package carries only the sources, the falsification patches, the README, the changelog and
  the licenses, and names its documentation.

## BUGS

- The template's lag check guards the CI pin, not this file; a change that matters to a user of
  the crate belongs in a release line here.
