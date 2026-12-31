# Update fixtures

Synthetic, for the `update::` tests. No private key is stored here.

- `payload.bin`: stand-in for the release exe. `SHA256SUMS.txt` lists its SHA-256 under the name `max-0.2.0-windows-x86_64.exe`.
- `SHA256SUMS.txt.minisig`: minisign signature of `SHA256SUMS.txt` made with the throwaway test key whose public half is `test.pub`.
- `slh.minisig` and `slh.pub` are the SLH-DSA signature of the same manifest and its public test key.
- `other.pub`: a second, unrelated public key (the "wrong key" case).

Regenerate the Ed25519 signature with `rsign sign -W -s <test.key> -x SHA256SUMS.txt.minisig -t "max test" SHA256SUMS.txt` after changing either file. `.gitattributes` turns off line-ending conversion, which would break the hash and signature.

For SLH-DSA, copy the manifest to an empty temporary directory. Run `minisign -G -W -p slh.pub -s test.key` and `minisign -Sm SHA256SUMS.txt -W -s test.key -x slh.minisig -t "MAX 0.2.0 Windows x86-64 0123456789012345678901234567890123456789"` with minisign 2.x. Copy only `slh.pub` and `slh.minisig` back and discard the temporary key.
