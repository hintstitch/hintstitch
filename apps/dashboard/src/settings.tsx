import { BuildSource } from "./build-source";
import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, useResource, type Project } from "./data";
import { ErrorLine, Form } from "./forms";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ProjectRepositories } from "./repositories";
export function ProjectSettings({
  list,
  project,
  onSelected,
  onSaved,
}: {
  list: Project[];
  project: string;
  onSelected: (id: string) => void;
  onSaved: (id: string) => void;
}) {
  const [id, setId] = useState(""),
    [name, setName] = useState(""),
    [origin, setOrigin] = useState(""),
    [identityPublicKey, setIdentityPublicKey] = useState(""),
    [copyStatus, setCopyStatus] = useState("");
  function select(project?: Project) {
    setId(project?.id ?? "");
    setName(project?.name ?? "");
    setOrigin(project?.origin ?? "");
    setIdentityPublicKey(project?.identityPublicKey ?? "");
    setCopyStatus("");
  }
  async function copyId() {
    try {
      await navigator.clipboard.writeText(id);
      setCopyStatus("Project ID copied.");
    } catch {
      setCopyStatus("Copy the project ID from the field.");
    }
  }
  return (
    <section className="settings">
      <h2>Projects</h2>
      <p>Manage the origins where visitors can submit feedback.</p>
      {list.map((p) => (
        <button
          className="record"
          key={p.id}
          onClick={() => {
            onSelected(p.id);
            select(p);
          }}
        >
          <b>{p.name}</b>
          <span>{p.origin}</span>
        </button>
      ))}
      {id && (
        <Button variant="outline" type="button" onClick={() => select()}>
          New project
        </Button>
      )}
      <Form
        key={id}
        submit={async () => {
          const project = await api<Project>(
            id ? "projects/" + id : "projects",
            id ? "PUT" : "POST",
            { name, origin, identityPublicKey: identityPublicKey.trim() || null },
          );
          select(project);
          onSaved(project.id);
        }}
      >
        {(busy) => (
          <>
            {id && (
              <>
                <label>
                  Project ID
                  <Input readOnly value={id} onFocus={(event) => event.currentTarget.select()} />
                </label>
                <div>
                  <Button variant="outline" type="button" onClick={() => void copyId()}>
                    Copy project ID
                  </Button>
                  <span className="ml-2" role="status">{copyStatus}</span>
                </div>
              </>
            )}
            <label>
              Project name
              <Input required value={name} onChange={(e) => setName(e.target.value)} />
            </label>
            <label>
              App origin
              <Input
                required
                type="url"
                placeholder="https://app.example.com"
                value={origin}
                onChange={(e) => setOrigin(e.target.value)}
              />
            </label>
            <label>
              Visitor identity public key (optional)
              <Input value={identityPublicKey} onChange={(e) => setIdentityPublicKey(e.target.value)}
                placeholder="Ed25519 public key (base64url)" spellCheck={false} />
            </label>
            <Button disabled={busy}>Save project</Button>
          </>
        )}
      </Form>
      {project && <BuildSource key={"build-" + project} project={project} />}
      {project && <ProjectRepositories key={project} project={project} />}
    </section>
  );
}
export function Members({ project }: { project: string }) {
  const path = "projects/" + project + "/members",
    cache = useQueryClient(),
    list = useResource<{ email: string; accepted: boolean }[]>(path);
  const [email, setEmail] = useState("");
  const refresh = () => cache.invalidateQueries({ queryKey: [path] });
  return (
    <section className="settings">
      <h2>Project members</h2>
      {list.isPending && <p>Loading members…</p>}
      <ErrorLine error={list.error} />
      {list.data?.map((m) => (
        <div className="record" key={m.email}>
          <div>
            <b>{m.email}</b>
            <small>{m.accepted ? "Member" : "Invited"}</small>
          </div>
          <Form
            submit={async () => {
              await api(path, "DELETE", { email: m.email });
              await refresh();
            }}
          >
            {(busy) => (
              <Button disabled={busy} variant="outline">
                Revoke
              </Button>
            )}
          </Form>
        </div>
      ))}
      <Form
        submit={async () => {
          await api(path, "POST", { email });
          setEmail("");
          await refresh();
        }}
      >
        {(busy) => (
          <>
            <label>
              Member email
              <Input
                required
                type="email"
                value={email}
                onChange={(e) => setEmail(e.target.value)}
              />
            </label>
            <Button disabled={busy}>Send invitation</Button>
          </>
        )}
      </Form>
    </section>
  );
}
