# Hintstitch Server

Hintstitch Server is the self-hosted service for visual feedback. A visitor points at a problem in a web app and describes it in context. The project team receives the report, asks follow-up questions and tracks its status.

Visitors submit annotated screenshots through the Hintstitch SDK in your application. Open Hintstitch Server in your browser to review reports in the inbox, reply privately and manage project access. Start with the [Docker walkthrough and self-hosting guide](docs/deployment.md).

## Start here

- [Add the feedback button to a React / TypeScript app](docs/react.md)
- [Deploy Hintstitch Server on Google Cloud Run](docs/cloud-run.md)
- [Run the complete demo locally with Docker and Mailpit](docs/deployment.md)

| Component | Responsibility |
| --- | --- |
| [Core](crates/core/README.md) | Validated text submissions and replay semantics |
| [Rust service](crates/server/README.md) | Rust HTTP service, storage and email delivery |
| [Built-in web interface](apps/dashboard/README.md) | Project administration, team inbox and conversations |
| [HTTP contract](api/README.md) | Visitor API used by the Hintstitch SDK |

Start with the [feedback journey](docs/feedback.md) and the [architecture decision](docs/adr/0001-project-boundary.md). The [Hintstitch SDK](https://github.com/hintstitch/hintstitch-sdk) provides the browser widget and React adapter.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for proposals and [SECURITY.md](SECURITY.md) for private reports.

## License

Source available under the [Elastic License 2.0](LICENSE).

[Connect ChatGPT, Codex or Claude Code to finalized reports](docs/plugin.md)
