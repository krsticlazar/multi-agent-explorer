# Tesseract TSV word boxes. Match neighboring words on the same line, ignoring punctuation.
BEGIN {
    FS = "\t"
    count = split(tolower(query), wanted, " ")
}
$1 == 5 && !found {
    line = $2 ":" $3 ":" $4 ":" $5
    word = tolower($12)
    gsub(/[^a-z0-9]/, "", word)
    if (word == "" || $7 / 2 < min_x || $7 / 2 > max_x) next
    if (line != previous || word != wanted[matched + 1]) matched = 0
    previous = line
    if (word != wanted[matched + 1]) next
    if (++matched == 1) {
        left = $7
        top = $8
    }
    if (matched == count) {
        print int((left + $7 + $9) / 4), int((top + $10 / 2) / 2)
        found = 1
    }
}
END { if (!found) exit 1 }
