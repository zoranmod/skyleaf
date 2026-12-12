# Explorer thumbnails

The release build stages `skyleaf_thumbnail.dll` and `skyleaf-thumbnail-worker.exe` beside the reader. Include both files, `pdfium.dll`, and the two scripts `tools/register.ps1` and `tools/thumbnail-registration.ps1` when preparing the release staging directory. The reader starts independently of the Shell extension.

The DLL implements `IInitializeWithStream` and `IThumbnailProvider`. Windows activates it in a multithreaded apartment and normally hosts it in the Shell thumbnail surrogate. The worker receives the Shell's read-only stream through local COM and returns premultiplied BGRA pixels through a short-lived pagefile mapping. A read-only stream without a filesystem name can also supply a thumbnail. The worker uses the same WIC orientation and scaling code as the viewer. Image formats require a Windows decoder.

Each Shell host admits three simultaneous requests. A request can return at most a 2048-pixel edge. PDFium reads a PDF from the stream on demand through 64 KiB blocks, so a PDF may be up to 4 GiB: the first page usually needs only the cross-reference table and a few hundred kilobytes. A PDF that opens without a password gets a thumbnail, owner-protected ones included; one that needs a password to open does not. A photo is decoded from memory and accepts at most 48 MiB of input and 120 million source pixels. Each decoder process runs in a kill-on-close Windows job with a 224 MiB commit limit, one allowed process and a 1.7-second wait. A failed extraction lets Explorer display its default icon.

The normal release profile aborts on panic. The worker build script compiles the dependency-free COM shim with unwinding enabled and stages the result under its registered filename. Ordinary workspace tests also exercise the COM panic boundary.

## Native checks

`python thumbnail/tests/probe.py <dll> <file> 256` measures the full COM request and reports the returned bitmap size and alpha mode. It can take a final output path for a top-down BGRA capture. It loads the DLL directly, so it also works with registration removed.

`tests/explorer.cpp` hosts a Windows Explorer folder view on a new, noninteractive desktop, requests 256-pixel icons, captures the folder and checks the effective PDF handler and forced Shell thumbnail extraction. Its file header gives the build command and arguments. Use a folder containing only generated fixtures.

`tests/job_limits.cpp` can take the worker's filename beside a test copy of the production DLL. Setting `SKYLEAF_TEST_JOB` to `sleep` tests the wall-clock cutoff, `memory` returns a 1×1 bitmap only if Windows denies a 256 MiB commit, and `dimensions` checks rejection of an invalid output header.
