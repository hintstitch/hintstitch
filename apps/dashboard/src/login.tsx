import { useCallback, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowUpRight } from "lucide-react";
import { api } from "./data";
import { Brand, Form } from "./forms";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { mountVerificationCode } from "../../../../hintstitch-sdk/packages/browser/src/verification-code";

const challengeKey = "hintstitch.team.challenge";

export function Login() {
  const [email, setEmail] = useState(""),
    [id, setId] = useState(() => sessionStorage.getItem(challengeKey) ?? "");
  const readCode = useRef<() => string>(() => "");
  const mountDigits = useCallback((group: HTMLFieldSetElement | null) => {
    if (!group) return;
    readCode.current = mountVerificationCode(group);
    return () => {
      group.querySelectorAll("input").forEach((digit) => digit.remove());
      readCode.current = () => "";
    };
  }, []);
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
              const { challengeId } = await api<{ challengeId: string }>(
                "challenges",
                "POST",
                { email },
              );
              sessionStorage.setItem(challengeKey, challengeId);
              setId(challengeId);
            } else {
              await api("sessions", "POST", {
                challengeId: id,
                code: readCode.current(),
              });
              sessionStorage.removeItem(challengeKey);
              await cache.invalidateQueries({ queryKey: ["sessions"] });
            }
          }}
        >
          {(busy) => (
            <>
              {id ? (
                <fieldset ref={mountDigits} className="verification-digits">
                  <legend>Verification code</legend>
                </fieldset>
              ) : (
                <label>
                  Email address
                  <Input
                    type="email"
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                    required
                    autoComplete="email"
                  />
                </label>
              )}
              <Button disabled={busy}>
                {id ? "Sign in" : "Email me a code"} <ArrowUpRight />
              </Button>
              {id && (
                <Button
                  type="button"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => {
                    sessionStorage.removeItem(challengeKey);
                    setId("");
                  }}
                >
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
