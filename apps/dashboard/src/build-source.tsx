import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, useResource } from "./data";
import { ErrorLine, Form } from "./forms";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

export function BuildSource({ project }: { project: string }) {
  const path = "projects/" + project + "/build-source";
  const cache = useQueryClient();
  const status = useResource<{ repository: string | null }>(path);
  const [url, setUrl] = useState("");
  const [token, setToken] = useState("");
  const repository = status.data?.repository;
  return <section>
    <h3>Source from deployed builds</h3>
    <p>CI publishes each build’s committed repository tree. The AI provider can read any text file to answer visitors. Visitors may learn private implementation details.</p>
    <ErrorLine error={status.error} />
    {status.isSuccess && <Form submit={async () => {
      if (repository) {
        await api(path, "DELETE");
        setToken("");
      } else {
        const result = await api<{ token: string }>(path, "POST", { repository: url });
        setToken(result.token);
      }
      await cache.invalidateQueries({ queryKey: [path] });
    }}>{busy => repository ? <>
      <p>{repository}</p>
      <label><input required type="checkbox" /> Delete all uploaded builds for this project</label>
      <Button disabled={busy}>Disconnect build source</Button>
    </> : <>
      <label>Build repository URL<Input type="url" required value={url} onChange={e => setUrl(e.target.value)} /></label>
      <label><input required type="checkbox" /> Allow whole-repository access for visitor answers</label>
      <Button disabled={busy}>Enable build uploads</Button>
    </>}</Form>}
    {token && <label>CI token (copy once into your CI secret store)<Input readOnly type="password" value={token} onFocus={e => e.target.select()} /></label>}
  </section>;
}
