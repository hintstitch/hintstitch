import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowUpRight } from "lucide-react";
import { api } from "./data";
import { Brand, Form } from "./forms";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
export function Login() {
  const [email, setEmail] = useState(""),
    [code, setCode] = useState(""),
    [id, setId] = useState("");
  const cache = useQueryClient();
  return (
    <main className="login">
      <section>
        <Brand />
        <h1>{id ? "Check your email" : "Team sign in"}</h1>
        <p>
          {id
            ? "Enter the six-digit verification code."
            : "Use the email address associated with your workspace."}
        </p>
        <Form
          submit={async () => {
            if (!id) {
              setId(
                (
                  await api<{ challengeId: string }>("challenges", "POST", {
                    email,
                  })
                ).challengeId,
              );
            } else {
              await api("sessions", "POST", { challengeId: id, code });
              await cache.invalidateQueries({ queryKey: ["sessions"] });
            }
          }}
        >
          {(busy) => (
            <>
              <label>
                {id ? "Verification code" : "Email address"}
                {id ? (
                  <Input
                    autoFocus
                    inputMode="numeric"
                    pattern="[0-9]{6}"
                    value={code}
                    onChange={(e) => setCode(e.target.value)}
                    required
                  />
                ) : (
                  <Input
                    type="email"
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                    required
                    autoComplete="email"
                  />
                )}
              </label>
              <Button disabled={busy}>
                {id ? "Sign in" : "Email me a code"} <ArrowUpRight />
              </Button>
              {id && (
                <Button type="button" variant="ghost" onClick={() => setId("")}>
                  Change email
                </Button>
              )}
            </>
          )}
        </Form>
      </section>
    </main>
  );
}
