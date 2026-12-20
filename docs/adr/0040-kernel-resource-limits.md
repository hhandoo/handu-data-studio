# ADR-0040: Kernel memory and processor-time limits set before ipykernel starts

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

D14 asks for OS job limits on every notebook, Python or Spark worker. Kernels are child processes started by `hds-kernel`. The workspace denies `unsafe` code, so `pre_exec` with `setrlimit` in Rust is not available. Windows Job Objects need a separate implementation.

## Decision

1. **Two limits, set in Notebooks > Python:** memory (address space, MiB, 512 MiB–4 TiB) and processor time (seconds, 10 s–30 days), empty for none. They are app preferences (`python.limit.memory_mb`, `python.limit.cpu_secs`), audit-logged when changed, and apply to every kernel started afterwards: notebooks in the editor, Notebook and Python script activities in the app and in the background runtime.
2. **How they are set:** when a limit is given on Unix, the kernel starts as `python -c <bootstrap> <memory> <cpu> -f conn.json`. The bootstrap calls `resource.setrlimit` with the same soft and hard value (never above an existing hard limit), then runs `ipykernel_launcher` with `runpy`. Code in the kernel cannot raise a hard limit. A limit that cannot be set makes the start fail; a kernel never runs without its limits.
3. **Effects:** past the memory limit, allocations raise `MemoryError` and the kernel goes on; past the processor time, the system stops the kernel and the cell or activity fails as a crash.
4. **Windows:** limits are not applied. The status says "not enforced on this operating system". A Job Object adapter is still to build.
5. **Kernel start retries the connection** when a socket is reset while the kernel is binding (seen with several kernels starting at once), until the start-up time is up.

## Consequences

- Runaway notebooks and scheduled scripts no longer take the whole computer's memory or a processor forever, on Linux.
- RLIMIT_AS counts reserved address space: libraries that reserve large virtual areas need a higher memory limit than they use.
- macOS applies RLIMIT_AS loosely and is not verified. Windows is not enforced. Network enforcement (the other half of D14) is not built.
