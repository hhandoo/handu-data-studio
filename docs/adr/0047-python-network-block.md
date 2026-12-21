# ADR-0047: Python kernels cut off from the network with Landlock and seccomp (Linux)

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

D14 asks for per-worker network enforcement, with strict-offline work refused where it cannot be enforced. Before this, code in a notebook or Python script activity could open sockets like any program the person runs, even in offline mode (ADR-0025, network-policy.md).

Constraints:
- The workspace denies `unsafe`, so the restriction cannot be applied in Rust between `fork` and `exec`.
- Kernels already start through a Python bootstrap that applies resource limits before `ipykernel_launcher` (ADR-0040).
- The app talks to a kernel over ZeroMQ: the kernel **binds** five loopback ports, and the app connects in. The `hds` SDK uses the kernel's own stdin channel. The kernel makes no outbound connection of its own.

## Decision

1. **When:** Python is cut off when offline mode is on, or when the new preference `python.block_network` is set (Notebooks > Python, audit-logged). A preference that cannot be read counts as blocked. It applies to every kernel started afterwards: notebooks in the editor, and Notebook and Python script activities in the app and the background runtime, which reads the settings for each run.
2. **How (Linux 6.7+, x86-64 and arm64):** the bootstrap, before ipykernel starts, applies two layers. Both are inherited by every process the kernel starts and cannot be lifted from inside:
   - **Landlock** (`PR_SET_NO_NEW_PRIVS`, then a ruleset handling TCP connect and bind). No TCP connection may be made, to any host, this machine included. Binding is allowed only on the kernel's own five ports.
   - **A seccomp filter** that:
     - allows only Unix, netlink and plain TCP sockets (no UDP, raw, packet, SCTP, MPTCP or other families or protocols);
     - refuses `io_uring_setup`, because io_uring could create sockets the filter never sees;
     - refuses `sendto`, `sendmsg` and `sendmmsg` with `MSG_FASTOPEN`;
     - refuses system calls made under another architecture or the x32 ABI.
3. **Refuse rather than run open:**
   - On Linux, if any step fails (Landlock older than ABI 4, a filter that is refused, an unknown architecture), the bootstrap exits with a message, and the kernel start fails with that message.
   - On Windows and macOS (`NETWORK_BLOCK_AVAILABLE` is false), a kernel that must be cut off is not started at all.
   - The Python panel says which of these applies.
4. **No new dependency:** the bootstrap uses `ctypes` and `struct` from the standard library.

## Consequences

- Offline mode now really stops Python code from reaching the network on Linux.
  - A real-Python test checks that TCP to a server on this machine, binding another port, UDP and UDP6 sockets, TCP Fast Open, and a subprocess's connection are all refused.
  - The same test checks that the kernel, the `hds` SDK and Unix sockets still work.
  - It also checks that an unblocked kernel does reach the same server.
- `%pip install` and any library that needs the network fail inside a cut-off kernel, as intended. Install packages offline, as before.
- **Known limits:**
  - A Unix socket that leads elsewhere (a proxy, a container engine socket) is still reachable. Landlock scoping of those sockets is future work.
  - Windows and macOS refuse to start cut-off kernels instead of enforcing the block: offline mode there stops notebooks and Python activities from running.
  - Kernels on Linux older than 6.7 are refused in the same way.
  - Spark (ADR-0053) cannot run in a cut-off kernel: its Python and Java sides talk over loopback ports. It is refused with that reason, and the block stops it even past the refusal.
