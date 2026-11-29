# Hintstitch

Hintstitch is a self-hosted visual feedback system. A visitor points at a problem in a web app and describes it in context. The project team receives the report, asks follow-up questions and tracks its status.

**Project stage:** design. This repository contains the product flow, component boundaries and a draft HTTP contract. The first runnable release is still ahead.

| Component | Responsibility |
| --- | --- |
| [Core](crates/core/README.md) | Feedback, conversations and status transitions |
| [Server](crates/server/README.md) | Rust HTTP service, storage and email delivery |
| [Dashboard](apps/dashboard/README.md) | Project administration and team inbox |
| [HTTP contract](api/README.md) | Versioned boundary with the browser SDK |

Start with the [feedback journey](docs/feedback.md) and the [architecture decision](docs/adr/0001-project-boundary.md). The browser client lives in the separate repository named `hintstitch-sdk`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for proposals and [SECURITY.md](SECURITY.md) for private reports.

## License

Source available under the [Elastic License 2.0](LICENSE).
