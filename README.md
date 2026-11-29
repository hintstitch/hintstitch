# Hintstitch

Hintstitch is a self-hosted visual feedback system. A visitor points at a problem in a web app and describes it in context. The project team receives the report, asks follow-up questions and tracks its status.

The Rust service, React team inbox and browser SDK support a complete feedback conversation, including annotated screenshots, private replies and project-scoped access. Start with the [Docker walkthrough and self-hosting guide](docs/deployment.md).

## Start here

- [Add the feedback button to a React / TypeScript app](docs/react.md)
- [Deploy the service and team dashboard on Google Cloud Run](docs/cloud-run.md)
- [Run the complete demo locally with Docker and Mailpit](docs/deployment.md)

| Component | Responsibility |
| --- | --- |
| [Core](crates/core/README.md) | Validated text submissions and replay semantics |
| [Server](crates/server/README.md) | Rust HTTP service, storage and email delivery |
| [Dashboard](apps/dashboard/README.md) | Project administration, team inbox and conversations |
| [HTTP contract](api/README.md) | Versioned boundary with the browser SDK |

Start with the [feedback journey](docs/feedback.md) and the [architecture decision](docs/adr/0001-project-boundary.md). The browser client lives in the separate repository named `hintstitch-sdk`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for proposals and [SECURITY.md](SECURITY.md) for private reports.

## License

Source available under the [Elastic License 2.0](LICENSE).

[Connect ChatGPT, Codex or Claude Code to finalized reports](docs/plugin.md)
