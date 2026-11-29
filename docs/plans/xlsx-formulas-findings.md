# S1: can calamine 0.38 return formula text, or must we read sheet XML?

> Planning note written against `main` at `9bfef8ef`. Check every path and line before relying on it; nothing here is built unless the code says so.

## Answer
Yes for xlsx/xlsm: `Reader::worksheet_formula(name) -> Range<String>` returns formula text per cell (no leading `=`), with shared-formula followers expanded. Two expansion bugs were reproduced (below), so it is not safe to compare text for equality without a guard.

## What I tried
- Crate `./probe` (calamine 0.38.0, feature `chrono` as in hq-oss `crates/hq-convert/Cargo.toml`, empty `[workspace]`). `cargo test --test probe -- --ignored --nocapture --test-threads=1` runs one `#[ignore]` test per fixture; each prints `worksheet_formula` and `worksheet_range` (cached values).
- Read calamine source: `src/xlsx/mod.rs` (`worksheet_formula`, `expand_shared_formula*`), `src/xlsx/cells_reader.rs` (`next_formula`, `read_formula_record`).
- Fixtures: `./fixtures/gen.py` generates everything. All are **synthetic, hand-built XML, NOT real Excel/Google Sheets/LibreOffice exports**.

## Observed (exact outputs; positions are relative to `range.start()`, add it for absolute row/col)
- `excel_shared.xlsx` (anchor `B1 ref="B1:B5" si=0`, empty followers `<f t="shared" si="0"/>`): range start (0,1). B1..B5 =
  `A1*$A$1+'S 1'!C$1+SUM(A1:A3)&"A1"` ... `A5*$A$1+'S 1'!C$1+SUM(A5:A7)&"A1"`. Correct: relative refs shifted, `$` anchors kept, quoted sheet name with space kept, range shifted, string literal `"A1"` untouched. Cached values returned separately by `worksheet_range` (`String("cached1")`...).
- `shared_tricky.xlsx`, anchor `'Bob''s Sheet'!A1+'Q1 A1'!B2+"A1 and $B$2"+SUM(A1:C3)+A$1+$A1+LOG10(A1)+Table1[Col A1]+IF(A1="x A1",1,2)`; row 2 follower gave
  `'Bob''s Sheet'!A2+'Q2 A2'!B3+"A1 and $B$2"+SUM(A2:C4)+A$1+$A2+LOG10(A2)+Table1[Col A2]+IF(A2="x A1",1,2)`.
  - **BUG 1:** a cell-like token inside a single-quoted sheet name is shifted (`'Q1 A1'` -> `'Q2 A2'`). The tokenizer only tracks `"` quoting (source: `in_quote` toggles on `"` only).
  - **BUG 2:** structured-ref column text is shifted (`Table1[Col A1]` -> `Table1[Col A2]`), despite the doc comment claiming structured refs are preserved.
  - OK: `"..."` literals (also containing `$B$2`), `LOG10(` not treated as a ref, `A$1`, `$A1`, ranges.
- `shared_orphan.xlsx`: follower with `si=3` and no anchor yields an empty string, which `worksheet_formula` silently drops (cell absent). Normal shared A2:A4 expanded `B2+1`, `B3+1`. No error.
- `gsheets_array_name_inline.xlsx`: array formula text only on the anchor (`TRANSPOSE(A1:A2)`; B2 has none, which matches the file); `MyName*2` returned as written (defined names not resolved); `_xlfn.CONCAT(...)` prefix retained; inlineStr cell read as value `String("hello")`. Named defined-name target not exposed via this call.
- `external_link.xlsx`: `[1]Sheet1!$A$1+1` returned verbatim (`[1]` is an index into externalLinks, not resolved; no externalLinks part was built, no error).
- `huge_dimension.xlsx` (`<dimension ref="A1:XFD1048576"/>`, one cell): fast, returns one cell; `worksheet_formula` only reserves capacity when dimension len < 100_000, and builds the range sparsely.
- `macro.xlsm` (macroEnabled content type, dummy vbaProject.bin): opens, formula `1+1`.
- `malformed.xlsx` (truncated XML): `formula ERR Xlsx(XmlEof("c"))`, `range ERR` same. Returns Err, no panic, no partial result.
- Whole-sheet read of the result: `Range::start()` is the first non-empty formula cell, so row ids must be computed as `start.row + r`.

## Not verified
- **LibreOffice fixtures were not made.** `soffice --headless --convert-to` aborts with "Abort trap: 6" for every format, also with `-env:UserInstallation=file://$PWD/fixtures/lo-profile` (LibreOffice 26.2.4.2, arm64). I was told not to read system logs. `fixtures/src/source.fods` (generated source) is kept but no LibreOffice-saved xlsx/ods/xls exists.
- **ods and xls were not run at all.** Source only: both implement `worksheet_formula` (`src/ods.rs:296`, `src/xls.rs:479`); xls decodes BIFF tokens, ods stores the raw `table:formula` text (likely with `of:=` and `[.A1]` syntax, unconfirmed). Whether they match xlsx text is unknown.
- Real Excel / Google Sheets output, real external-link workbooks, real xlsm with macros, genuinely huge sheets (memory/time), and `next_cell_with_formula` behaviour are untested. Orphan/huge/malformed cases are one synthetic file each.

## Meaning for a read-back reader comparing formula text by row id
- No need to parse sheet XML for plain, shared and array-anchor formulas: calamine gives per-cell text, and for ordinary cases the expanded follower text equals what a writer would emit.
- Equality of text is unsafe where BUG 1/2 apply (sheet names or table column names containing cell-like tokens, in shared formulas only; non-shared cells are verbatim). A mismatch there would be a false "changed".
- Dropped orphan shared followers and unresolved `[n]`/defined names mean "no formula" and "unresolved" are not distinguishable from empty.
- Formula text is not normalised (`_xlfn.` prefixes, case, whitespace as stored), so compare only text produced by the same path.
- Index by absolute position (start offset + relative).

## Recommendation
Use `worksheet_formula` as the primary reader for xlsx/xlsm. Treat shared-formula-expanded text as the weak spot: either compare normalised text and fall back to the raw `<f>` anchor+offset when the sheet name or structured refs contain digits, or use `next_cell_with_formula_metadata` (reports shared anchor/derived index) to detect shared cells and skip text comparison for them. Report/upstream BUG 1 and 2. Re-run ods/xls and LibreOffice fixtures on a machine where soffice works before relying on those formats.

## Addendum: real LibreOffice files (run by the lead, outside the worker sandbox)
`soffice` works outside the sandbox. The generated `source.fods` lacked the `of` namespace, so formulas were saved as literals; with `xmlns:of` added (`src/source-lead.fods`) it was converted to xlsx, ods and xls and probed with calamine 0.38.0.
- **xlsx:** every cell carries its own full formula (no shared formulas in this file). Relative refs, `$` anchors, ranges, string literals and quoted sheet names (`'It''s'!A1`) came back correctly.
- **ods:** formula text is OpenFormula (`of:=[.A1]+[.B1]`, `[$'Other Sheet'.A2]`). It is not comparable with xlsx text without a translator.
- **xls:** only the cross sheet column returned text, without quoting (`Other Sheet!A1+It's!A1`); the other four formula columns returned nothing. Treat xls formula reading as unusable.

For WS7: accept only xlsx for read back (convert or refuse ods and xls), and compare text produced by the same reader on both sides.
Still unverified: real Excel and Google Sheets exports (the owner needs to supply those files).
