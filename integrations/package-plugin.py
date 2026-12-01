"""Build installable Hintstitch plugins for a specific self-hosted team domain."""

import argparse
import json
from pathlib import Path
from urllib.parse import urlsplit
from zipfile import ZipFile, ZIP_DEFLATED


def write_json(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def build_claude(origin, output):
    root = output / "claude-code"
    manifest = ".claude-plugin/plugin.json"
    write_json(root / manifest, {
        "name": "hintstitch",
        "version": "0.2.0",
        "description": "Read finalized feedback, screenshots and conversations from your Hintstitch projects.",
        "author": {"name": "Hintstitch"},
        "mcpServers": {"hintstitch": {"type": "http", "url": origin + "/mcp"}},
    })
    write_json(output / ".claude-plugin/marketplace.json", {
        "name": "hintstitch-team",
        "owner": {"name": "Hintstitch"},
        "metadata": {"description": "Integrations for Hintstitch Server."},
        "plugins": [{"name": "hintstitch", "source": "./claude-code",
                     "description": "Read finalized feedback from your Hintstitch projects."}],
    })
    with ZipFile(output / "hintstitch-claude-code.zip", "w", ZIP_DEFLATED) as archive:
        archive.write(root / manifest, manifest)


def build(origin, output):
    build_claude(origin, output)
    for platform in ("chatgpt", "codex"):
        root = output / platform
        manifest = {
            "$schema": "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json",
            "name": "hintstitch",
            "version": "0.2.0",
            "description": "Read finalized feedback, screenshots and conversations from your Hintstitch projects.",
        }
        mcp = {"$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": {"hintstitch": {
            "type": "streamable-http",
            "url": origin + "/mcp",
            "extensions": {"com.openai": {"auth": {
                "type": "oauth",
                "client": {
                    "mode": "provided",
                    "clientId": "hintstitch-" + platform,
                    "tokenEndpointAuthMethod": "none" if platform == "codex" else "client_secret_basic",
                },
                "baseScopes": ["reports:read"],
            }}},
        }}}
        write_json(root / "plugin.json", manifest)
        write_json(root / "mcp.json", mcp)
        with ZipFile(output / f"hintstitch-{platform}.zip", "w", ZIP_DEFLATED) as archive:
            for filename in ("plugin.json", "mcp.json"):
                archive.write(root / filename, filename)
    write_json(output / ".agents/plugins/marketplace.json", {
        "name": "hintstitch-team",
        "interface": {"displayName": "Hintstitch"},
        "plugins": [{"name": "hintstitch", "source": {"source": "local", "path": "./codex"}}],
    })


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("origin", help="Hintstitch Server origin")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    origin = urlsplit(args.origin)
    loopback = origin.scheme == "http" and origin.hostname in ("localhost", "127.0.0.1", "::1")
    if ((origin.scheme != "https" and not loopback) or not origin.hostname or origin.username is not None
            or origin.path not in ("", "/") or origin.query or origin.fragment):
        parser.error("Supply an HTTPS team origin or an HTTP loopback origin.")
    build(args.origin.rstrip("/"), args.output)
