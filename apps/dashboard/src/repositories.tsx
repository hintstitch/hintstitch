import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { api, date, HttpError, useResource } from "./data";
import { ErrorLine, Form } from "./forms";

type Repository = {
  id: string;
  url: string;
  ref: string | null;
  paths: string[];
  updatedAt: number;
};

type RepositoryPreview = {
  draft: {
    id: string;
    url: string;
    ref: string | null;
    paths: string[];
    files: { path: string; text: string }[];
    expiresAt: number;
    revision: number | null;
  };
  signature: string;
};

function RepositoryEditor({
  path,
  repository,
  onClose,
}: {
  path: string;
  repository: Repository | null;
  onClose: () => void;
}) {
  const cache = useQueryClient();
  const [url, setUrl] = useState(repository?.url ?? "");
  const [ref, setRef] = useState(repository?.ref ?? "");
  const [paths, setPaths] = useState(repository?.paths.join("\n") ?? "");
  const [preview, setPreview] = useState<RepositoryPreview | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const tokenInput = useRef<HTMLInputElement>(null);

  async function loadPreview() {
    const token = tokenInput.current?.value.trim();
    if (tokenInput.current) tokenInput.current.value = "";
    const filePaths = paths
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean);
    if (!filePaths.length) throw new Error("Enter at least one file path.");
    const result = await api<RepositoryPreview>(path + "/preview", "POST", {
      id: repository?.id,
      url: url.trim(),
      ref: ref.trim() || null,
      paths: filePaths,
      token: token || undefined,
    }).catch((error: unknown) => {
      if (error instanceof HttpError) {
        switch (error.code) {
          case "repository_unavailable":
            throw new Error("Could not load the files. Check the URL, reference, paths and token.");
          case "invalid_repository_file":
            throw new Error("Select regular text files within the repository size limits.");
          case "invalid_request":
            throw new Error("Enter a GitHub.com or GitLab.com repository URL, valid file paths and an optional reference.");
        }
      }
      throw error;
    });
    setConfirmed(false);
    setPreview(result);
  }

  if (preview) {
    return (
      <Form
        key="approval"
        submit={async () => {
          if (!confirmed) return;
          try {
            await api(path, "PUT", preview);
          } catch (error) {
            if (error instanceof HttpError && error.code === "repository_limit") {
              throw new Error(
                "This project has reached its repository or file size limit. Select fewer files or remove an existing link.",
              );
            }
            if (error instanceof HttpError && [400, 409].includes(error.status)) {
              throw new Error(
                "The preview expired or the repository already exists or changed. Check the saved links and preview again.",
              );
            }
            throw error;
          }
          await cache.invalidateQueries({ queryKey: [path] });
          onClose();
        }}
      >
        {(busy) => (
          <>
            <h4>Review files for AI context</h4>
            <p>
              Hintstitch sends these file contents to your configured AI provider. The
              assistant may use them in replies visitors can read.
            </p>
            {preview.draft.files.map((file) => (
              <figure className="repository-file" key={file.path}>
                <figcaption>{file.path}</figcaption>
                <pre tabIndex={0} aria-label={`Contents of ${file.path}`}>
                  <code>{file.text}</code>
                </pre>
              </figure>
            ))}
            <label className="repository-confirmation">
              <input
                type="checkbox"
                required
                checked={confirmed}
                disabled={busy}
                onChange={(event) => setConfirmed(event.target.checked)}
              />
              I have reviewed these files and approve their use in visitor conversations.
            </label>
            <div className="repository-actions">
              <Button type="submit" disabled={busy || !confirmed}>
                Approve and save
              </Button>
              <Button
                type="button"
                variant="outline"
                disabled={busy}
                onClick={() => setPreview(null)}
              >
                Back to editing
              </Button>
            </div>
          </>
        )}
      </Form>
    );
  }

  return (
    <Form key="preview" submit={loadPreview}>
      {(busy) => (
        <>
          <label>
            Repository URL
            <Input
              required
              type="url"
              placeholder="https://github.com/owner/repository"
              value={url}
              disabled={busy}
              onChange={(event) => setUrl(event.target.value)}
            />
            <small>Use a GitHub.com or GitLab.com repository.</small>
          </label>
          <label>
            Branch, tag or commit (optional)
            <Input
              value={ref}
              placeholder="Repository default branch"
              spellCheck={false}
              disabled={busy}
              onChange={(event) => setRef(event.target.value)}
            />
          </label>
          <label>
            File paths, one per line
            <Textarea
              required
              placeholder="docs/help.md"
              spellCheck={false}
              value={paths}
              disabled={busy}
              onChange={(event) => setPaths(event.target.value)}
            />
          </label>
          <label>
            Read-only access token (optional)
            <Input
              ref={tokenInput}
              type="password"
              autoComplete="new-password"
              disabled={busy}
            />
            <small>
              Required for private repositories. Hintstitch uses it only to load
              this preview.
            </small>
          </label>
          <div className="repository-actions">
            <Button type="submit" disabled={busy}>
              {busy ? "Loading files…" : "Preview files"}
            </Button>
            <Button type="button" variant="outline" disabled={busy} onClick={onClose}>
              Cancel
            </Button>
          </div>
        </>
      )}
    </Form>
  );
}

export function ProjectRepositories({ project }: { project: string }) {
  const path = "projects/" + encodeURIComponent(project) + "/repositories";
  const cache = useQueryClient();
  const list = useResource<Repository[]>(path);
  const [editing, setEditing] = useState<Repository | null>();
  const [removing, setRemoving] = useState<string>();

  return (
    <section className="project-repositories">
      <h3>Code repositories for {project}</h3>
      <p>
        Give the feedback assistant context from selected files so it can answer
        questions and ask more specific follow-ups.
      </p>
      {list.isPending && <p>Loading repositories…</p>}
      <ErrorLine error={list.error} />
      {list.data?.map((repository) => (
        <div className="record repository-record" key={repository.id}>
          <div>
            <b>{repository.url}</b>
            <small>
              {repository.ref || "Default branch"} · Approved {date(repository.updatedAt)}
            </small>
            <small>{repository.paths.join(", ")}</small>
          </div>
          {removing === repository.id ? (
            <Form
              submit={async () => {
                await api(path + "/" + encodeURIComponent(repository.id), "DELETE");
                await cache.invalidateQueries({ queryKey: [path] });
                setRemoving(undefined);
              }}
            >
              {(busy) => (
                <div className="repository-actions">
                  <Button size="sm" disabled={busy}>Confirm removal</Button>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={busy}
                    onClick={() => setRemoving(undefined)}
                  >
                    Cancel
                  </Button>
                </div>
              )}
            </Form>
          ) : (
            <div className="repository-actions">
              <Button
                size="sm"
                variant="outline"
                disabled={editing !== undefined || removing !== undefined}
                onClick={() => setEditing(repository)}
              >
                Edit
              </Button>
              <Button
                size="sm"
                variant="outline"
                disabled={editing !== undefined || removing !== undefined}
                onClick={() => setRemoving(repository.id)}
              >
                Remove
              </Button>
            </div>
          )}
        </div>
      ))}
      {editing !== undefined ? (
        <RepositoryEditor path={path} repository={editing} onClose={() => setEditing(undefined)} />
      ) : list.isSuccess && (
        <Button
          type="button"
          variant="outline"
          disabled={removing !== undefined}
          onClick={() => setEditing(null)}
        >
          Add repository
        </Button>
      )}
    </section>
  );
}
