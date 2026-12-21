# Update fixtures

Synthetic, for the `update::` tests. No private key is stored here.

- `payload.bin`: stand-in for the release exe. `SHA256SUMS.txt` lists its SHA-256 under the name `max-0.2.0-windows-x86_64.exe`.
- `SHA256SUMS.txt.minisig`: minisign signature of `SHA256SUMS.txt` made with the throwaway test key whose public half is `test.pub`.
- `other.pub`: a second, unrelated public key (the "wrong key" case).

Regenerate with `rsign sign -W -s <test.key> -x SHA256SUMS.txt.minisig -t "max test" SHA256SUMS.txt` after changing either file. `.gitattributes` turns off line-ending conversion, which would break the hash and signature.
