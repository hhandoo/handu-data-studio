<div align="center">

<img src="apps/desktop/assets/brand/handuforge-512.png" alt="handuFORGE logo" width="140">

# handuFORGE

**Model. Connect. Explore.**

The local-first desktop workbench for data.<br>
Explore files, query databases, run notebooks and schedule pipelines, all on your own computer.

[![Latest release](https://img.shields.io/github/v/release/hhandoo/handu-forge?label=release&color=2563eb)](https://github.com/hhandoo/handu-forge/releases/latest)
[![CI](https://github.com/hhandoo/handu-forge/actions/workflows/ci.yml/badge.svg?branch=dev&event=pull_request)](https://github.com/hhandoo/handu-forge/actions/workflows/ci.yml)
[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-2563eb)](LICENSE)
![Platforms: Linux, Windows, macOS](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%20%7C%20macOS-475569)
![No telemetry](https://img.shields.io/badge/telemetry-none-16a34a)

[**Download**](#download) ·
[**Features**](#features) ·
[**User guide**](USER_GUIDE.md) ·
[**Documentation**](docs/README.md) ·
[**Contributing**](CONTRIBUTING.md)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/sql-studio-dark.png">
  <img src="docs/images/sql-studio-light.png" alt="SQL Studio: a query over a CSV file, with its results below" width="100%">
</picture>

</div>

## Why handuFORGE

Working with data often means a database client, a notebook server, a modelling tool, a scheduler and a cloud account. handuFORGE puts that work in one desktop application, over one project folder that you own.

- **Local-first.** There is no account, no server and no subscription. Your files and results stay on your computer.
- **No telemetry.** No analytics, usage tracking or automatic crash reports. See [PRIVACY.md](PRIVACY.md).
- **Built for large files.** Rows load in pages as you scroll, and queries run in the engine, outside the interface.
- **Careful with your data.** App upgrades back up their database first, destructive actions ask for confirmation, and read-only connections refuse writes.
- **Open.** Apache 2.0, with [every design decision](docs/adr/README.md), [known defect](ISSUE_REGISTER.md) and [test result](TEST_REPORT.md) written down in this repository.

## Features

| Workspace | What you can do |
| --- | --- |
| **Data Explorer** | Open CSV, Parquet, JSON, Excel, ODS, SQLite and DuckDB files. Sort, filter, search, profile and export them. |
| **Connections** | Browse PostgreSQL, MySQL, MariaDB, SQLite and DuckDB. Passwords go to the system vault or an encrypted file. |
| **SQL Studio** | Query local files or a connection in tabs, with completion, formatting, query plans, history and saved queries. |
| **Notebooks** | Run Python and SQL cells in standard `.ipynb` files. A notebook from someone else runs nothing until you trust it. |
| **Data Preparation** | Clean, reshape and join data with 21 kinds of step, and preview the result of each one. |
| **Data Modeler** | Draw ER models, import them from a database, generate DDL for four databases, and compare a model with a live schema. |
| **Pipelines** | Connect SQL, copy, recipe, notebook, Python and quality activities in a graph, with branches, loops and resume. |
| **Schedules** | Start pipelines by time, cron, file arrival, another pipeline or a SQL condition, with a history that explains every run. |
| **Source Control** | Use Git with a notebook-aware diff and a secret scanner. Push and pull happen only when you click them. |
| **Warehouse** | Keep local DuckDB warehouses with incremental, merge and SCD2 loads, load history and backups. |
| **Catalogue** | Document your data with notes and a glossary, follow column lineage, and check quality with rules. |

### A closer look

<table>
  <tr>
    <td width="50%"><img src="docs/images/data-explorer.png" alt="Data Explorer showing a CSV file as a paged table"><br><b>Data Explorer</b>: open a file and start browsing</td>
    <td width="50%"><img src="docs/images/data-modeler.png" alt="Data Modeler showing three related tables"><br><b>Data Modeler</b>: a schema imported from a database</td>
  </tr>
  <tr>
    <td><img src="docs/images/pipelines.png" alt="A pipeline of four activities after a successful run"><br><b>Pipelines</b>: activities, dependencies and the run monitor</td>
    <td><img src="docs/images/lineage.png" alt="Lineage graph of a warehouse table"><br><b>Lineage</b>: where a table's data comes from and goes</td>
  </tr>
  <tr>
    <td><img src="docs/images/data-quality.png" alt="Data quality rules and their latest results"><br><b>Data quality</b>: rules, scores and failing checks</td>
    <td><img src="docs/images/source-control.png" alt="Source Control showing changes to a notebook cell"><br><b>Source Control</b>: a diff that understands notebook cells</td>
  </tr>
</table>

<sub>Screenshots of the real app with sample data, taken by its <a href="apps/desktop/integration_test/ui_tour_test.dart">automated UI tour</a> on Linux.</sub>

## Download

Get the latest version from the [**Releases page**](https://github.com/hhandoo/handu-forge/releases/latest).

| System | File | Requirements |
| --- | --- | --- |
| **Debian, Ubuntu** | `handu-forge-<version>-linux-x64.deb` | x86-64 |
| **Other Linux** | `handu-forge-<version>-linux-x64.AppImage` | x86-64 |
| **Windows** | `handu-forge-<version>-windows-x64-setup.exe` | x64 |
| **macOS** | `handu-forge-<version>-macos-arm64.dmg` | Apple Silicon, macOS 12 or later |

> [!IMPORTANT]
> The Windows and macOS packages are not signed by a known developer yet, so the system warns before the first start. [INSTALLATION.md](INSTALLATION.md) explains what to do.

Each release includes `SHA256SUMS`, a software bill of materials, and a build provenance record for every file. To check a download:

```bash
sha256sum -c SHA256SUMS --ignore-missing
```

```bash
gh attestation verify <file> --repo hhandoo/handu-forge
```

### What each platform includes

| | Linux | Windows | macOS |
| --- | :---: | :---: | :---: |
| All eleven workspaces | ✅ | ✅ | ✅ |
| Python for notebooks | Bundled | Use your own | Use your own |
| Apache Spark (local mode) | Bundled | Planned | Planned |
| Schedules while the app is closed | ✅ | Planned | Planned |

## Quick start

1. **Open a file.** Press <kbd>Ctrl</kbd>+<kbd>O</kbd> and choose a CSV, Parquet or Excel file. It opens as a table.
2. **Query it.** Press <kbd>Ctrl</kbd>+<kbd>T</kbd> for a SQL console:

   ```sql
   SELECT region, sum(amount) AS total
   FROM read_csv_auto('/data/sales.csv')
   GROUP BY region
   ORDER BY total DESC;
   ```

3. **Run it.** Press <kbd>Ctrl</kbd>+<kbd>Enter</kbd>.
4. **Keep it.** Create a project to hold your saved queries, recipes, notebooks and pipelines.

On macOS, use <kbd>⌘</kbd> instead of <kbd>Ctrl</kbd>. The [user guide](USER_GUIDE.md) covers every workspace.

## Performance

Engine timings from one run each, on 4 virtual CPUs with 15 GB of memory, over 10 million rows:

| Step | CSV (456 MB) | Parquet (141 MB) |
| --- | ---: | ---: |
| Open the file | 466 ms | 19 ms |
| Show the first page | 94 ms | 11 ms |
| Show a sorted page | 526 ms | 137 ms |
| Run a `GROUP BY` query | 419 ms | 39 ms |

[PERFORMANCE_REPORT.md](PERFORMANCE_REPORT.md) has the method, the commands to repeat it, and more results. Windows and macOS have not been measured.

## Privacy and security

The app opens a network connection only for:

1. databases you configure;
2. update checks on GitHub Releases, which you can turn off;
3. an update you approved;
4. Git remotes, when you clone, fetch, pull or push.

One [network policy](docs/architecture/network-policy.md) in the engine decides on all of them, and offline mode blocks items 2 to 4. Code that you run in a notebook or script has your account's own network access. On Linux 6.7 or later you can block it.

Passwords and tokens are kept in the system's credential vault or an encrypted file. They are never written to projects or logs.

Read the [security design](docs/architecture/security.md) and the [threat model](docs/architecture/threat-model.md). To report a vulnerability, follow [SECURITY.md](SECURITY.md) and please don't open a public issue.

## How it works

The interface is written in Flutter and the engine in Rust. They run in one process, joined by a thin bridge.

```mermaid
flowchart TB
    UI["<b>Desktop app</b><br>Flutter: workspaces, data grid, SQL editor"]
    BR["<b>Bridge</b><br>flutter_rust_bridge"]
    subgraph ENGINE["Rust engine"]
        direction LR
        DATA["<b>Data</b><br>files, connectors,<br>warehouse, preparation"]
        WORK["<b>Automation</b><br>pipelines, schedules,<br>notebooks"]
        GOV["<b>Governance</b><br>catalogue, lineage,<br>quality, Git"]
        CORE["<b>Core</b><br>network policy, credentials,<br>metadata, updates"]
    end
    UI --> BR --> ENGINE
    DATA --> DUCK[("DuckDB and<br>local files")]
    DATA --> DB[("Your databases")]
    WORK --> PY["Python kernels"]
```

| Folder | Contents |
| --- | --- |
| [`apps/desktop`](apps/desktop) | The Flutter application |
| [`packages`](packages) | Dart packages: design system, data grid, SQL editor |
| [`crates`](crates) | The engine: 17 Rust crates, each tested on its own |
| [`docs`](docs) | Architecture, decisions, development and release guides |
| [`scripts`](scripts) | Packaging, CI and development scripts |

Start with the [architecture overview](docs/architecture/overview.md).

## Build from source

You need Rust 1.89 or later, Flutter 3.50 or later, and your platform's C/C++ tools. [The build guide](docs/development/building.md) lists the packages for each system.

```bash
git clone https://github.com/hhandoo/handu-forge.git
```

```bash
cd handu-forge/apps/desktop && flutter run -d linux
```

Use `-d windows` or `-d macos` on those systems. The first build compiles DuckDB, so it takes several minutes. To run the engine's tests, use `cargo test --workspace` in the repository's root folder.

## Project status

handuFORGE is young and under active development. Version 0.2.0 was the first stable release, and it was for Linux only. Version 0.2.1 brought Windows and macOS back.

- **Linux** is the main development platform and the most tested one.
- **Windows and macOS** builds pass their automated tests in CI, but have had little use by hand.
- **Before 1.0**, details may change between versions. Keep backups of projects you care about.

[KNOWN_ISSUES.md](KNOWN_ISSUES.md) lists current limits, [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) what is built, and [CHANGELOG.md](CHANGELOG.md) what changed.

## Help and contributing

- **Questions and problems:** see [SUPPORT.md](SUPPORT.md).
- **Bugs and ideas:** [open an issue](https://github.com/hhandoo/handu-forge/issues/new/choose).
- **Code and documentation:** read [CONTRIBUTING.md](CONTRIBUTING.md) first. Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

Licensed under the [Apache License 2.0](LICENSE). See also [NOTICE](NOTICE).

handuFORGE is built on open source, including [Flutter](https://flutter.dev), [Rust](https://www.rust-lang.org), [DuckDB](https://duckdb.org), [SQLite](https://sqlite.org), [libgit2](https://libgit2.org) and [flutter_rust_bridge](https://github.com/fzyzcjy/flutter_rust_bridge). Every package carries the full list of licences in `THIRD_PARTY_NOTICES.txt`.
