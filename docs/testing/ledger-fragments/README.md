# Ledger fragments

Parallel work streams add their removal records here as `<topic>.md` instead of editing `text-test-ledger.md`
(avoids merge conflicts). `npm run docs:ledger` merges every fragment (sorted by file name, this README excluded)
into the "Removal fragments" section of the ledger. A fragment may also reclassify a test file with a single-line
comment: `<!-- classify: someFile.test.mjs | behaviour | note -->`.
