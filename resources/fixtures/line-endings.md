# Line endings

The parser tests construct LF, CRLF, standalone CR, and mixed inputs dynamically
so repository checkout settings cannot rewrite the bytes under test.
