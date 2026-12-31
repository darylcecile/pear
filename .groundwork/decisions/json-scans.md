# Keep JSON views inside the runtime

Status: accepted.

Use the document scanner for path selection and whitespace removal. It must
validate skipped values and apply the same depth and duplicate rules. A missing
path has no token, so the empty String distinguishes it from every JSON value.

Plain keys can point into the immutable document text. Escaped keys need
decoded owners. A replacement creates new text and nodes together and invalidates
old cursors. A public String cannot borrow a token: it needs a terminator and
its own character cache, and could outlive replacement. Return owned tokens
or append directly to a mutable builder after checking the cursor. Do not add
language lifetime rules or expose pointers.
