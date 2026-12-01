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
    [origin, setOrigin] = useState(""),
    [identityPublicKey, setIdentityPublicKey] = useState("");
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
            setId(p.id);
            setOrigin(p.origin);
            setIdentityPublicKey(p.identityPublicKey ?? "");
          }}
        >
          <b>{p.id}</b>
          <span>{p.origin}</span>
        </button>
      ))}
      <Form
        submit={async () => {
          await api("projects", "POST", { id, origin, identityPublicKey: identityPublicKey.trim() || null });
          onSaved(id);
          setId("");
          setOrigin("");
          setIdentityPublicKey("");
        }}
      >
        {(busy) => (
          <>
            <label>
              Project ID
              <Input
                required
                pattern="[A-Za-z0-9_\-]+"
                value={id}
                onChange={(e) => setId(e.target.value)}
              />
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
