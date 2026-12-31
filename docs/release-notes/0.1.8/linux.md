MAX 0.1.8 is the first Linux release (x86-64).

- MAX runs on Wayland and X11 with a working OpenGL driver. The installer adds an application launcher, icon, and `max` command under `~/.local` without root access.
- MAX can open projects through symbolic links and uses Linux process start times to help distinguish live Claude Code sessions from reused process IDs.
- **Update & restart** verifies the signature and checksum before installing a newer Linux release. MAX restores the previous binary if the new one fails to start.
- The new **Documentation** menu covers how MAX works, session statuses, keyboard shortcuts, privacy, and licenses. It includes **About MAX** and a link for reporting problems. **Want to delete sessions?** links to MASKL.

Use minisign 2.x to verify the new SLH-DSA signature. For a first install, download `max-0.1.8-linux-x86_64.tar.gz`, `SHA256SUMS.txt`, and `SHA256SUMS.txt.minisig`. Follow the Linux instructions to verify the archive and run the installer. [Linux install instructions](https://github.com/krsticlazar/multi-agent-explorer#linux-x86-64)

If you also use Windows, v0.1.4 through v0.1.7 cannot verify the new signature. Replace the Windows exe manually once.
