#!/usr/bin/env python3
"""Builds core/demo/demo.json: the made-up PRs, diffs, briefs, comments and threads that
`BATON_DEMO=1` shows. Nothing in it is real. It makes a small fictional app ("Orbit") in a
scratch git repo, one branch per PR (stacked PRs branch from the PR below), and keeps each
PR's real `git diff` against its base.

Times are written as minutes before now ("-90"), and Baton turns them into dates when it loads.

    python3 scripts/demo-data.py
"""

import json
import os
import subprocess
import tempfile
import textwrap

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "core", "demo", "demo.json")
REPO = "orbit-hq/orbit"
VIEWER = "maya-chen"
TEAM = ["sam-okafor", "lena-park", "diego-ruiz", "priya-nair", "tom-becker"]


def d(s):
    return textwrap.dedent(s).lstrip("\n")


# The app on main.
MAIN = {
    "package.json": d("""
        {
          "name": "orbit",
          "private": true,
          "workspaces": ["server", "web"],
          "devDependencies": {
            "typescript": "5.7.2",
            "vite": "6.0.7",
            "vitest": "2.1.8"
          }
        }
        """),
    "server/src/db/migrations/0041_projects.sql": d("""
        create table projects (
          id uuid primary key default gen_random_uuid(),
          workspace_id uuid not null references workspaces(id),
          name text not null,
          created_at timestamptz not null default now()
        );

        create index projects_workspace_id on projects (workspace_id);
        """),
    "server/src/db/migrations/0012_invites.sql": d("""
        create table legacy_invites (
          id serial primary key,
          email text not null,
          workspace_id uuid not null,
          token text not null
        );
        """),
    "server/src/billing/plans.ts": d("""
        export type Plan = "free" | "team" | "business";

        export interface PlanLimits {
          seats: number;
          projects: number;
          apiCallsPerMonth: number;
        }

        export const LIMITS: Record<Plan, PlanLimits> = {
          free: { seats: 3, projects: 5, apiCallsPerMonth: 10_000 },
          team: { seats: 25, projects: 100, apiCallsPerMonth: 500_000 },
          business: { seats: 500, projects: 5_000, apiCallsPerMonth: 10_000_000 },
        };

        export function limitsFor(plan: Plan): PlanLimits {
          return LIMITS[plan];
        }
        """),
    "server/src/api/router.ts": d("""
        import { Router } from "express";
        import { requireAuth } from "./middleware/auth";
        import { projects } from "./projects";
        import { tasks } from "./tasks";

        export const api = Router();

        api.use(requireAuth);
        api.use("/projects", projects);
        api.use("/tasks", tasks);
        """),
    "server/src/api/middleware/auth.ts": d("""
        import type { NextFunction, Request, Response } from "express";
        import { findKey } from "../../auth/keys";

        export async function requireAuth(req: Request, res: Response, next: NextFunction) {
          const header = req.header("authorization") ?? "";
          const key = header.startsWith("Bearer ") ? await findKey(header.slice(7)) : null;
          if (!key) {
            res.status(401).json({ error: "unauthorized" });
            return;
          }
          req.workspaceId = key.workspaceId;
          req.apiKeyId = key.id;
          next();
        }
        """),
    "server/src/webhooks/deliver.ts": d("""
        import { db } from "../db";
        import { sign } from "./sign";

        export interface Delivery {
          id: string;
          url: string;
          event: string;
          payload: unknown;
          attempts: number;
        }

        export async function deliver(delivery: Delivery): Promise<void> {
          const body = JSON.stringify(delivery.payload);
          const res = await fetch(delivery.url, {
            method: "POST",
            headers: { "content-type": "application/json", "x-orbit-signature": sign(body) },
            body,
          });
          if (!res.ok) {
            await db.query("update webhook_deliveries set failed_at = now() where id = $1", [delivery.id]);
            return;
          }
          await db.query("update webhook_deliveries set delivered_at = now() where id = $1", [delivery.id]);
        }
        """),
    "server/src/permissions/projects.ts": d("""
        import { db } from "../db";

        export type Role = "viewer" | "editor" | "admin";

        export async function roleFor(userId: string, projectId: string): Promise<Role | null> {
          const { rows } = await db.query(
            "select role from project_members where user_id = $1 and project_id = $2",
            [userId, projectId],
          );
          return rows[0]?.role ?? null;
        }

        export async function canEdit(userId: string, projectId: string): Promise<boolean> {
          const role = await roleFor(userId, projectId);
          return role === "editor" || role === "admin";
        }
        """),
    "server/test/webhooks.test.ts": d("""
        import { describe, expect, it } from "vitest";
        import { deliver } from "../src/webhooks/deliver";
        import { fakeServer } from "./helpers";

        describe("deliver", () => {
          it("marks a delivery delivered", async () => {
            const server = await fakeServer(200);
            await deliver({ id: "d1", url: server.url, event: "task.created", payload: {}, attempts: 0 });
            await new Promise((r) => setTimeout(r, 50));
            expect(server.requests).toHaveLength(1);
          });
        });
        """),
    "web/src/pages/Billing.tsx": d("""
        import { usePlan } from "../hooks/usePlan";
        import { PlanCard } from "../components/PlanCard";

        export function Billing() {
          const plan = usePlan();
          if (!plan) return null;
          return (
            <section className="billing">
              <h1>Billing</h1>
              <PlanCard plan={plan} />
            </section>
          );
        }
        """),
    "web/src/components/DueDatePicker.tsx": d("""
        import { format } from "date-fns";

        interface Props {
          value: Date | null;
          onChange: (date: Date) => void;
        }

        export function DueDatePicker({ value, onChange }: Props) {
          return (
            <input
              type="date"
              value={value ? format(value, "yyyy-MM-dd") : ""}
              onChange={(e) => onChange(new Date(e.target.value))}
            />
          );
        }
        """),
    "web/src/pages/Settings.tsx": d("""
        export function Settings() {
          return (
            <section className="settings">
              <h1>Settings</h1>
              <p>Changes are saved automaticaly.</p>
            </section>
          );
        }
        """),
    "web/src/onboarding/steps.ts": d("""
        export const STEPS = ["create-project", "invite-team"] as const;
        """),
}

# Each PR: what it changes, on top of which branch, and how GitHub sees it.
# "files" maps a path to its full new content, or None to delete it.
PRS = [
    # --- Usage-based billing: a stack of four ---------------------------------------------
    dict(n=1201, branch="maya/billing-1-usage-table", base="main", author=VIEWER,
         title="Billing 1/4: add a usage_events table",
         ws="billing", review="APPROVED", approved=["sam-okafor"], checks="SUCCESS", age=-1500,
         body=d("""
            First PR of usage-based billing. It adds the table that each billable event lands in, and nothing writes to it yet.

            ```mermaid
            flowchart LR
              A[API call] --> B[usage_events]
              B --> C[daily rollup]
              C --> D[Billing page]
            ```

            ### Testing
            - `npm run db:migrate` on a fresh database.
            """),
         files={
            "server/src/db/migrations/0042_usage_events.sql": d("""
                create table usage_events (
                  id bigserial primary key,
                  workspace_id uuid not null references workspaces(id),
                  api_key_id uuid references api_keys(id),
                  kind text not null check (kind in ('api_call', 'seat', 'storage_mb')),
                  quantity integer not null default 1,
                  occurred_at timestamptz not null default now()
                );

                create index usage_events_workspace_time on usage_events (workspace_id, occurred_at);
                """),
            "server/src/billing/usage.ts": d("""
                import { db } from "../db";

                export type UsageKind = "api_call" | "seat" | "storage_mb";

                export interface UsageEvent {
                  workspaceId: string;
                  apiKeyId?: string;
                  kind: UsageKind;
                  quantity?: number;
                }

                export async function recordUsage(event: UsageEvent): Promise<void> {
                  await db.query(
                    "insert into usage_events (workspace_id, api_key_id, kind, quantity) values ($1, $2, $3, $4)",
                    [event.workspaceId, event.apiKeyId ?? null, event.kind, event.quantity ?? 1],
                  );
                }
                """),
         }),
    dict(n=1202, branch="maya/billing-2-record-calls", base="maya/billing-1-usage-table", author=VIEWER,
         title="Billing 2/4: record each API call as a usage event",
         ws="billing", checks="SUCCESS", age=-1320,
         body=d("""
            Every authenticated API call now writes one `api_call` usage event. The write happens after the response, so a slow insert never delays the caller.

            ### Testing
            - Call `GET /api/projects` and check that `usage_events` has one new row.
            """),
         files={
            "server/src/api/middleware/usage.ts": d("""
                import type { NextFunction, Request, Response } from "express";
                import { recordUsage } from "../../billing/usage";
                import { logger } from "../../logger";

                // Counts the call once the response is sent, so it never slows the request down.
                export function countUsage(req: Request, res: Response, next: NextFunction) {
                  res.on("finish", () => {
                    if (res.statusCode >= 500) return;
                    recordUsage({ workspaceId: req.workspaceId, apiKeyId: req.apiKeyId, kind: "api_call" }).catch((err) =>
                      logger.warn({ err }, "usage event dropped"),
                    );
                  });
                  next();
                }
                """),
            "server/src/api/router.ts": d("""
                import { Router } from "express";
                import { requireAuth } from "./middleware/auth";
                import { countUsage } from "./middleware/usage";
                import { projects } from "./projects";
                import { tasks } from "./tasks";

                export const api = Router();

                api.use(requireAuth);
                api.use(countUsage);
                api.use("/projects", projects);
                api.use("/tasks", tasks);
                """),
         }),
    dict(n=1203, branch="maya/billing-3-rollup", base="maya/billing-2-record-calls", author=VIEWER,
         title="Billing 3/4: roll usage up by day",
         ws="billing", checks="SUCCESS", age=-1100,
         body=d("""
            A nightly job sums yesterday's usage events into `usage_daily`, one row per workspace and kind. The Billing page reads only the daily rows.
            """),
         files={
            "server/src/db/migrations/0043_usage_daily.sql": d("""
                create table usage_daily (
                  workspace_id uuid not null references workspaces(id),
                  kind text not null,
                  day date not null,
                  quantity bigint not null,
                  primary key (workspace_id, kind, day)
                );
                """),
            "server/src/billing/rollup.ts": d("""
                import { db } from "../db";

                // Sums one day of usage events. Running it twice for a day gives the same rows.
                export async function rollUp(day: string): Promise<number> {
                  const { rowCount } = await db.query(
                    `insert into usage_daily (workspace_id, kind, day, quantity)
                     select workspace_id, kind, $1::date, sum(quantity)
                     from usage_events
                     where occurred_at >= $1::date and occurred_at < $1::date + 1
                     group by workspace_id, kind
                     on conflict (workspace_id, kind, day) do update set quantity = excluded.quantity`,
                    [day],
                  );
                  return rowCount ?? 0;
                }
                """),
            "server/test/rollup.test.ts": d("""
                import { describe, expect, it } from "vitest";
                import { rollUp } from "../src/billing/rollup";
                import { insertEvents, rows } from "./helpers";

                describe("rollUp", () => {
                  it("sums a day per workspace and kind", async () => {
                    await insertEvents([{ kind: "api_call", quantity: 2 }, { kind: "api_call", quantity: 3 }]);
                    await rollUp("2026-12-16");
                    expect(await rows("usage_daily")).toEqual([expect.objectContaining({ quantity: 5 })]);
                  });

                  it("gives the same rows when run twice", async () => {
                    await rollUp("2026-12-16");
                    await rollUp("2026-12-16");
                    expect(await rows("usage_daily")).toHaveLength(1);
                  });
                });
                """),
         }),
    dict(n=1204, branch="maya/billing-4-page", base="maya/billing-3-rollup", author=VIEWER,
         title="Billing 4/4: show this month's usage on the Billing page",
         ws="billing", checks="SUCCESS", age=-900,
         body=d("""
            The Billing page shows API calls this month against the plan's limit, with a bar that turns amber at 80%.

            | Before | After |
            | --- | --- |
            | Plan only | Plan and usage |
            """),
         files={
            "web/src/pages/Billing.tsx": d("""
                import { usePlan } from "../hooks/usePlan";
                import { useUsage } from "../hooks/useUsage";
                import { PlanCard } from "../components/PlanCard";
                import { UsageBar } from "../components/UsageBar";

                export function Billing() {
                  const plan = usePlan();
                  const usage = useUsage("api_call");
                  if (!plan) return null;
                  return (
                    <section className="billing">
                      <h1>Billing</h1>
                      <PlanCard plan={plan} />
                      {usage && <UsageBar label="API calls this month" used={usage.total} limit={plan.limits.apiCallsPerMonth} />}
                    </section>
                  );
                }
                """),
            "web/src/components/UsageBar.tsx": d("""
                interface Props {
                  label: string;
                  used: number;
                  limit: number;
                }

                export function UsageBar({ label, used, limit }: Props) {
                  const share = Math.min(used / limit, 1);
                  return (
                    <div className="usage-bar">
                      <span>{label}</span>
                      <div className="track">
                        <div className={share >= 0.8 ? "fill warn" : "fill"} style={{ width: `${share * 100}%` }} />
                      </div>
                      <span>
                        {used.toLocaleString()} of {limit.toLocaleString()}
                      </span>
                    </div>
                  );
                }
                """),
         }),
    # --- Search v2: a stack of drafts ------------------------------------------------------
    dict(n=1186, branch="maya/search-1-documents", base="main", author=VIEWER, draft=True,
         title="Search 1/3: add a search_documents table with a tsvector index",
         ws="search", checks="SUCCESS", age=-4300,
         body="Draft. The table search reads from, kept in step with projects and tasks by later PRs.\n",
         files={
            "server/src/db/migrations/0044_search_documents.sql": d("""
                create table search_documents (
                  workspace_id uuid not null,
                  kind text not null,
                  ref_id uuid not null,
                  title text not null,
                  body tsvector not null,
                  primary key (kind, ref_id)
                );

                create index search_documents_body on search_documents using gin (body);
                """),
         }),
    dict(n=1187, branch="maya/search-2-index", base="maya/search-1-documents", author=VIEWER, draft=True,
         title="Search 2/3: index projects and tasks when they change",
         ws="search", checks="SUCCESS", age=-4100,
         body="Draft. Writes a search document in the same transaction as each project or task write.\n",
         files={
            "server/src/search/index.ts": d("""
                import type { Tx } from "../db";

                export async function indexDocument(tx: Tx, kind: "project" | "task", id: string, workspaceId: string, title: string, text: string) {
                  await tx.query(
                    `insert into search_documents (workspace_id, kind, ref_id, title, body)
                     values ($1, $2, $3, $4, to_tsvector('simple', $4 || ' ' || $5))
                     on conflict (kind, ref_id) do update set title = excluded.title, body = excluded.body`,
                    [workspaceId, kind, id, title, text],
                  );
                }
                """),
         }),
    dict(n=1191, branch="maya/search-3-box", base="maya/search-2-index", author=VIEWER, draft=True,
         title="Search 3/3: a search box in the top bar",
         ws="search", checks="PENDING", age=-3900,
         body="Draft. ⌘K opens a search box that lists projects and tasks as you type.\n",
         files={
            "web/src/components/SearchBox.tsx": d("""
                import { useState } from "react";
                import { useSearch } from "../hooks/useSearch";

                export function SearchBox() {
                  const [query, setQuery] = useState("");
                  const results = useSearch(query);
                  return (
                    <div className="search-box">
                      <input autoFocus placeholder="Search projects and tasks" value={query} onChange={(e) => setQuery(e.target.value)} />
                      <ul>
                        {results.map((r) => (
                          <li key={r.refId}>{r.title}</li>
                        ))}
                      </ul>
                    </div>
                  );
                }
                """),
         }),
    # --- Onboarding checklist: two PRs, the bottom one conflicts ---------------------------
    dict(n=1176, branch="maya/onboarding-1-steps", base="main", author=VIEWER,
         title="Onboarding 1/2: track which checklist steps a workspace has done",
         ws="onboarding", checks="SUCCESS", mergeable="CONFLICTING", age=-5200,
         body="Stores each finished onboarding step, so the checklist survives a reload.\n",
         files={
            "web/src/onboarding/steps.ts": d("""
                export const STEPS = ["create-project", "invite-team", "connect-calendar", "create-task"] as const;

                export type Step = (typeof STEPS)[number];

                export function nextStep(done: Set<Step>): Step | null {
                  return STEPS.find((s) => !done.has(s)) ?? null;
                }
                """),
         }),
    dict(n=1177, branch="maya/onboarding-2-checklist", base="maya/onboarding-1-steps", author=VIEWER,
         title="Onboarding 2/2: show the checklist on the home page",
         ws="onboarding", checks="SUCCESS", age=-5000,
         body="Shows the checklist until every step is done.\n",
         files={
            "web/src/onboarding/Checklist.tsx": d("""
                import { STEPS, type Step } from "./steps";

                const LABELS: Record<Step, string> = {
                  "create-project": "Create a project",
                  "invite-team": "Invite your team",
                  "connect-calendar": "Connect a calendar",
                  "create-task": "Create a task",
                };

                export function Checklist({ done }: { done: Set<Step> }) {
                  if (STEPS.every((s) => done.has(s))) return null;
                  return (
                    <ol className="checklist">
                      {STEPS.map((s) => (
                        <li key={s} className={done.has(s) ? "done" : ""}>
                          {LABELS[s]}
                        </li>
                      ))}
                    </ol>
                  );
                }
                """),
         }),
    # --- API key rate limits: an agent is still working ------------------------------------
    dict(n=1209, branch="maya/api-rate-limits", base="main", author=VIEWER,
         title="Rate-limit API keys per minute by plan",
         ws="ratelimit", checks="SUCCESS", review="CHANGES_REQUESTED", changes=["diego-ruiz"], waiting=2, age=-700,
         body=d("""
            Each API key gets a per-minute budget from its plan. A call over budget gets `429` with a `retry-after` header.

            ### Testing
            - Send 61 calls in a minute with a free-plan key. The 61st gets `429`.
            """),
         files={
            "server/src/api/middleware/rateLimit.ts": d("""
                import type { NextFunction, Request, Response } from "express";
                import { redis } from "../../redis";
                import { planFor } from "../../billing/workspaces";

                const PER_MINUTE = { free: 60, team: 600, business: 6_000 } as const;

                export async function rateLimit(req: Request, res: Response, next: NextFunction) {
                  const plan = await planFor(req.workspaceId);
                  const window = Math.floor(Date.now() / 60_000);
                  const key = `rate:${req.apiKeyId}:${window}`;
                  const count = await redis.incr(key);
                  if (count === 1) await redis.expire(key, 60);
                  if (count > PER_MINUTE[plan]) {
                    res.setHeader("retry-after", String(60 - (Math.floor(Date.now() / 1000) % 60)));
                    res.status(429).json({ error: "rate_limited" });
                    return;
                  }
                  next();
                }
                """),
            "server/src/api/router.ts": d("""
                import { Router } from "express";
                import { requireAuth } from "./middleware/auth";
                import { rateLimit } from "./middleware/rateLimit";
                import { projects } from "./projects";
                import { tasks } from "./tasks";

                export const api = Router();

                api.use(requireAuth);
                api.use(rateLimit);
                api.use("/projects", projects);
                api.use("/tasks", tasks);
                """),
         }),
    # --- Flaky tests ---------------------------------------------------------------------
    dict(n=1215, branch="maya/flaky-webhook-test", base="main", author=VIEWER,
         title="Wait for the webhook request instead of sleeping 50 ms",
         ws="flaky", checks="FAILURE", age=-240,
         body="The webhook test slept 50 ms and failed on slow runners. It now waits for the request itself.\n",
         files={
            "server/test/webhooks.test.ts": d("""
                import { describe, expect, it } from "vitest";
                import { deliver } from "../src/webhooks/deliver";
                import { fakeServer } from "./helpers";

                describe("deliver", () => {
                  it("marks a delivery delivered", async () => {
                    const server = await fakeServer(200);
                    await deliver({ id: "d1", url: server.url, event: "task.created", payload: {}, attempts: 0 });
                    await server.waitForRequests(1);
                    expect(server.requests).toHaveLength(1);
                  });
                });
                """),
         }),
    dict(n=1216, branch="maya/flaky-due-dates", base="main", author=VIEWER,
         title="Freeze the clock in the due date tests",
         ws="flaky", checks="SUCCESS", review="APPROVED", approved=["lena-park"], age=-180,
         body="The due date tests read the real clock and failed around midnight UTC.\n",
         files={
            "web/src/components/DueDatePicker.test.tsx": d("""
                import { afterEach, beforeEach, expect, it, vi } from "vitest";
                import { render, screen } from "@testing-library/react";
                import { DueDatePicker } from "./DueDatePicker";

                beforeEach(() => vi.useFakeTimers({ now: new Date("2026-03-10T23:30:00Z") }));
                afterEach(() => vi.useRealTimers());

                it("shows the picked day", () => {
                  render(<DueDatePicker value={new Date("2026-03-11T00:00:00Z")} onChange={() => {}} />);
                  expect(screen.getByDisplayValue("2026-03-11")).toBeTruthy();
                });
                """),
         }),
    # --- Not linked to a thread ------------------------------------------------------------
    dict(n=1220, branch="maya/bump-vite", base="main", author=VIEWER,
         title="Bump vite to 6.1.0",
         ws=None, checks="SUCCESS", age=-60,
         body="Routine bump.\n",
         files={
            "package.json": MAIN["package.json"].replace('"vite": "6.0.7"', '"vite": "6.1.0"'),
         }),
    # --- Review requests -----------------------------------------------------------------
    dict(n=1198, branch="sam/webhook-retries", base="main", author="sam-okafor", kind="requested",
         title="Retry failed webhook deliveries with exponential backoff",
         checks="SUCCESS", age=-400,
         body=d("""
            A failed delivery is retried up to 6 times, after 1, 2, 4, 8, 16 and 32 minutes. After the last try the delivery is marked failed and the workspace admin gets an email.

            ### Why
            Customers lose events when their endpoint has a short outage.
            """),
         files={
            "server/src/webhooks/deliver.ts": d("""
                import { db } from "../db";
                import { queue } from "../queue";
                import { notifyAdmins } from "../email/webhookFailed";
                import { sign } from "./sign";

                export interface Delivery {
                  id: string;
                  url: string;
                  event: string;
                  payload: unknown;
                  attempts: number;
                }

                const MAX_ATTEMPTS = 6;

                export function backoffMinutes(attempt: number): number {
                  return 2 ** attempt;
                }

                export async function deliver(delivery: Delivery): Promise<void> {
                  const body = JSON.stringify(delivery.payload);
                  const res = await fetch(delivery.url, {
                    method: "POST",
                    headers: { "content-type": "application/json", "x-orbit-signature": sign(body) },
                    body,
                  }).catch(() => null);
                  if (res?.ok) {
                    await db.query("update webhook_deliveries set delivered_at = now() where id = $1", [delivery.id]);
                    return;
                  }
                  const attempts = delivery.attempts + 1;
                  if (attempts >= MAX_ATTEMPTS) {
                    await db.query("update webhook_deliveries set failed_at = now() where id = $1", [delivery.id]);
                    await notifyAdmins(delivery);
                    return;
                  }
                  await queue.add("webhook", { ...delivery, attempts }, { delay: backoffMinutes(attempts - 1) * 60_000 });
                }
                """),
            "server/test/backoff.test.ts": d("""
                import { expect, it } from "vitest";
                import { backoffMinutes } from "../src/webhooks/deliver";

                it("doubles the wait each attempt", () => {
                  expect([0, 1, 2, 3, 4, 5].map(backoffMinutes)).toEqual([1, 2, 4, 8, 16, 32]);
                });
                """),
         }),
    dict(n=1211, branch="lena/due-date-timezone", base="main", author="lena-park", kind="requested",
         title="Keep the picked due date in the user's time zone",
         checks="SUCCESS", age=-520,
         body="`new Date(\"2026-03-11\")` parses as UTC midnight, so users west of UTC saw the day before. The picker now builds the date in local time.\n",
         files={
            "web/src/components/DueDatePicker.tsx": d("""
                import { format, parse } from "date-fns";

                interface Props {
                  value: Date | null;
                  onChange: (date: Date) => void;
                }

                export function DueDatePicker({ value, onChange }: Props) {
                  return (
                    <input
                      type="date"
                      value={value ? format(value, "yyyy-MM-dd") : ""}
                      onChange={(e) => onChange(parse(e.target.value, "yyyy-MM-dd", new Date()))}
                    />
                  );
                }
                """),
         }),
    dict(n=1192, branch="kenji/audit-csv", base="main", author="kenji-ito", kind="requested",
         title="Export the audit log as CSV",
         checks="SUCCESS", age=-2600,
         body="Admins can download the last 90 days of the audit log as a CSV from Settings → Security.\n",
         files={
            "server/src/audit/export.ts": d("""
                import { db } from "../db";

                const COLUMNS = ["occurred_at", "actor_email", "action", "target"] as const;

                function cell(value: unknown): string {
                  const s = String(value ?? "");
                  return /[",\\n]/.test(s) ? `"${s.replaceAll('"', '""')}"` : s;
                }

                export async function auditCsv(workspaceId: string): Promise<string> {
                  const { rows } = await db.query(
                    `select ${COLUMNS.join(", ")} from audit_log
                     where workspace_id = $1 and occurred_at > now() - interval '90 days'
                     order by occurred_at desc`,
                    [workspaceId],
                  );
                  return [COLUMNS.join(","), ...rows.map((r) => COLUMNS.map((c) => cell(r[c])).join(","))].join("\\n");
                }
                """),
         }),
    # --- Teammates' PRs (the Platform team section) -------------------------------------
    dict(n=1205, branch="diego/permission-cache", base="main", author="diego-ruiz", kind="team",
         title="Cache project roles for the length of a request",
         checks="SUCCESS", requested=["lena-park"], age=-800,
         body="A task list page asked for the same project role up to 40 times. Roles are now cached on the request.\n",
         files={
            "server/src/permissions/projects.ts": d("""
                import { db } from "../db";
                import { requestCache } from "../requestCache";

                export type Role = "viewer" | "editor" | "admin";

                export async function roleFor(userId: string, projectId: string): Promise<Role | null> {
                  return requestCache().remember(`role:${userId}:${projectId}`, async () => {
                    const { rows } = await db.query(
                      "select role from project_members where user_id = $1 and project_id = $2",
                      [userId, projectId],
                    );
                    return rows[0]?.role ?? null;
                  });
                }

                export async function canEdit(userId: string, projectId: string): Promise<boolean> {
                  const role = await roleFor(userId, projectId);
                  return role === "editor" || role === "admin";
                }
                """),
         }),
    dict(n=1213, branch="priya/drop-legacy-invites", base="main", author="priya-nair", kind="team",
         title="Drop the legacy_invites table",
         checks="SUCCESS", requested=["sam-okafor"], age=-1000,
         body="Nothing has read `legacy_invites` since March. This drops it.\n",
         files={
            "server/src/db/migrations/0045_drop_legacy_invites.sql": d("""
                -- Nothing reads this table since invites moved to workspace_invites in March.
                drop table if exists legacy_invites;
                """),
         }),
    dict(n=1218, branch="tom/settings-typo", base="main", author="tom-becker", kind="team",
         title="Fix a typo on the Settings page",
         checks="SUCCESS", review="APPROVED", approved=["priya-nair"], age=-90,
         body="\"automaticaly\" → \"automatically\".\n",
         files={
            "web/src/pages/Settings.tsx": MAIN["web/src/pages/Settings.tsx"].replace("automaticaly", "automatically"),
         }),
    dict(n=1219, branch="sam/signing-secret-rotation", base="main", author="sam-okafor", kind="team", draft=True,
         title="Let admins rotate the webhook signing secret",
         checks="PENDING", age=-150,
         body="Draft. Both secrets sign deliveries for 24 hours after a rotation.\n",
         files={
            "server/src/webhooks/sign.ts": d("""
                import { createHmac } from "node:crypto";
                import { secretsFor } from "./secrets";

                // During a rotation both secrets sign, comma-separated, so receivers can switch over.
                export function sign(body: string, workspaceId: string): string {
                  return secretsFor(workspaceId)
                    .map((s) => createHmac("sha256", s).update(body).digest("hex"))
                    .join(",");
                }
                """),
         }),
]

WORKSTREAMS = {
    "billing": ("T-demo-billing", "Usage-based billing", "idle"),
    "search": ("T-demo-search", "Search v2", "idle"),
    "onboarding": ("T-demo-onboarding", "Onboarding checklist", "idle"),
    "ratelimit": ("T-demo-ratelimit", "API key rate limits", "running_tools"),
    "flaky": ("T-demo-flaky", "Flaky tests", "idle"),
}

BRIEFS = {
    1198: dict(call="skim", why="Low risk: it changes how failures retry, not what gets sent.",
               summary="Failed webhook deliveries now retry six times with doubling waits, then email the workspace admins. Today a failure is final.",
               looks=[("server/src/webhooks/deliver.ts", "}).catch(() => null);", "A network error now counts as a failure and retries; check that a timeout can't keep the worker busy for minutes."),
                      ("server/src/webhooks/deliver.ts", "await notifyAdmins(delivery);", "Admins get one email per failed delivery, so a dead endpoint could send hundreds of emails.")]),
    1211: dict(call="approve", why="A one-line fix with no hard rule matched.",
               summary="The due date picker now parses the picked day in the user's time zone. Before, users west of UTC saw the day before.",
               looks=[]),
    1192: dict(call="read", why="It exports personal data (actor emails) from the audit log.",
               summary="Admins can download 90 days of the audit log as CSV. It quotes cells with commas, quotes or newlines.",
               looks=[("server/src/audit/export.ts", "const COLUMNS", "The export includes actor emails; check who can reach this route."),
                      ("server/src/audit/export.ts", "return [COLUMNS.join", "The whole file is built in memory; a large workspace could have millions of rows.")]),
    1205: dict(call="skim", why="Low risk: the same query, run once per request.",
               summary="Project roles are cached for the length of one request, so a task list asks the database once instead of up to 40 times.",
               looks=[("server/src/permissions/projects.ts", "return requestCache().remember", "If a request changes a role and then checks it, it reads the old role from the cache.")]),
    1213: dict(call="read", why="Hard rule: it changes the database schema (drop table).",
               summary="Drops the legacy_invites table, which nothing has read since March.",
               looks=[("server/src/db/migrations/0045_drop_legacy_invites.sql", "drop table if exists legacy_invites;", "Dropping a table can't be undone; check that no report or backup job still reads it.")]),
    1218: dict(call="approve", why="Copy only: one word on one page.",
               summary="Fixes the spelling of \"automatically\" on the Settings page.", looks=[]),
    1201: dict(call="read", why="Hard rule: it adds a database migration.",
               summary="Adds the usage_events table that billable events will land in, with an index by workspace and time. Nothing writes to it yet.",
               looks=[("server/src/db/migrations/0042_usage_events.sql", "id bigserial primary key,", "At one row per API call this table grows fast; consider a partition by month.")]),
    1202: dict(call="skim", why="It writes a row per API call, after the response.",
               summary="Every authenticated API call now records one api_call usage event once the response is sent. A failed insert is logged and dropped.",
               looks=[("server/src/api/middleware/usage.ts", "if (res.statusCode >= 500) return;", "4xx responses still count as billable calls; confirm that's what billing wants."),
                      ("server/src/api/middleware/usage.ts", "logger.warn({ err }, \"usage event dropped\"),", "A dropped event is never retried, so an outage undercounts usage.")]),
    1203: dict(call="read", why="Hard rule: it adds a database migration.",
               summary="A nightly job sums each day's usage events into usage_daily. Running it twice gives the same rows.",
               looks=[("server/src/billing/rollup.ts", "where occurred_at >= $1::date", "The day boundary is the database's time zone, not the workspace's.")]),
    1204: dict(call="skim", why="UI only, behind no flag.",
               summary="The Billing page shows API calls this month against the plan limit. The bar turns amber at 80%.",
               looks=[("web/src/components/UsageBar.tsx", "const share = Math.min(used / limit, 1);", "A plan with a limit of 0 divides by zero and shows NaN.")]),
    1176: dict(call="skim", why="Small and typed; it only adds steps and a helper.",
               summary="Adds two onboarding steps and a nextStep helper that finds the first step not done yet. It conflicts with main, where steps.ts changed since.",
               looks=[("web/src/onboarding/steps.ts", "return STEPS.find", "Steps are checked in list order, so a user who connects a calendar first still sees Create a project next.")]),
    1177: dict(call="approve", why="UI only, and it renders nothing once onboarding is done.",
               summary="Shows the onboarding checklist on the home page until every step is done.", looks=[]),
    1215: dict(call="approve", why="Test only, no hard rule matched.",
               summary="The webhook test now waits for the request instead of sleeping 50 ms. It needs a waitForRequests helper that main doesn't have yet, which is why CI fails.",
               looks=[("server/test/webhooks.test.ts", "await server.waitForRequests(1);", "fakeServer has no waitForRequests on main; this line is the CI failure.")]),
    1216: dict(call="approve", why="Test only, no hard rule matched.",
               summary="Freezes the clock in the due date tests at 23:30 UTC, the time they used to fail.", looks=[]),
    1220: dict(call="approve", why="A minor version bump of a build tool.",
               summary="Bumps vite from 6.0.7 to 6.1.0.", looks=[]),
    1209: dict(call="read", why="It can block customers' API calls.",
               summary="Each API key gets a per-minute budget by plan, and calls over it get 429 with retry-after.",
               looks=[("server/src/api/middleware/rateLimit.ts", "const plan = await planFor(req.workspaceId);", "This adds a plan lookup to every API call; it could come from the key."),
                      ("server/src/api/middleware/rateLimit.ts", "if (count === 1) await redis.expire(key, 60);", "If the process dies between incr and expire, the key never expires.")]),
}

REVIEW_COMMENTS = {
    1209: [
        dict(id=9001, author="diego-ruiz", path="server/src/api/middleware/rateLimit.ts", at="const plan = await planFor(req.workspaceId);",
             body="This is one more database round trip on every call. Could the key carry the plan?", age=-300),
        dict(id=9002, author="diego-ruiz", path="server/src/api/middleware/rateLimit.ts", at="if (count === 1) await redis.expire(key, 60);",
             body="Use `SET key 1 EX 60 NX` and then `INCR`, or a Lua script, so the expiry can't get lost.", age=-290),
    ],
    1198: [
        dict(id=9010, author="lena-park", path="server/src/webhooks/deliver.ts", at="await notifyAdmins(delivery);",
             body="Can we send one digest per endpoint per day instead? A dead endpoint would email the admins a lot.", age=-200),
        dict(id=9011, author="sam-okafor", path="server/src/webhooks/deliver.ts", at="await notifyAdmins(delivery);",
             body="Good call. I'll batch them in a follow-up and keep this PR to the retries.", age=-180, reply_to=9010),
    ],
}

CONVERSATION = {
    1198: [
        dict(id=9020, author="lena-park", body="Looks good apart from the email volume, see my comment.", state="COMMENTED", age=-199),
    ],
    1209: [
        dict(id=9021, author="diego-ruiz", body="Two changes before this ships, both in the middleware.", state="CHANGES_REQUESTED", age=-280),
    ],
    1201: [
        dict(id=9022, author="sam-okafor", body="Schema looks right. Approving the bottom of the stack.", state="APPROVED", age=-1000),
    ],
}

CATCH_UPS = {
    "T-demo-flaky": dict(status="Waiting on CI for #1215", waiting=False,
        you=("Fix the flaky webhook test and the due date tests, one PR each.", -300),
        since=[("Both PRs are open. #1216 freezes the clock and is approved. #1215 replaces the 50 ms sleep with `waitForRequests`, but `fakeServer` doesn't have that helper on main yet, so its test job fails. I'll add the helper next.", -230)]),
    "T-demo-ratelimit": dict(status="Answering Diego's review on #1209", waiting=False,
        you=("Address Diego's two comments on #1209.", -60),
        since=[("Working on it. I'm moving the plan onto the API key row, so the middleware needs no extra query.", -20)]),
    "T-demo-billing": dict(status="Stack is green and waiting on review", waiting=True,
        you=("Open the billing stack as four PRs, bottom first.", -1600),
        since=[("All four PRs are open and green. #1201 is approved. Should I ask for reviews on the other three in #team-platform?", -880)]),
}

CHECK_NAMES = ["build", "test (server)", "test (web)", "lint", "typecheck"]


def git(cwd, *args):
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True).stdout


def write(cwd, files):
    for path, content in files.items():
        full = os.path.join(cwd, path)
        if content is None:
            if os.path.exists(full):
                os.remove(full)
            continue
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w") as f:
            f.write(content)


def line_of(patch_files, path, needle):
    content = patch_files.get(path)
    if content is None:
        raise SystemExit(f"no {path} in the PR")
    for n, line in enumerate(content.splitlines(), 1):
        if needle in line:
            return n
    raise SystemExit(f"{needle!r} not in {path}")


def main():
    tmp = tempfile.mkdtemp(prefix="baton-demo-")
    git(tmp, "init", "-q", "-b", "main")
    git(tmp, "config", "user.email", "demo@example.com")
    git(tmp, "config", "user.name", "Demo")
    write(tmp, MAIN)
    git(tmp, "add", "-A")
    git(tmp, "commit", "-qm", "main")

    prs, patches, contents = [], {}, {}
    for p in PRS:
        git(tmp, "checkout", "-q", "-B", p["branch"], p["base"])
        write(tmp, p["files"])
        git(tmp, "add", "-A")
        git(tmp, "commit", "-qm", p["title"])
        patch = git(tmp, "diff", f"{p['base']}..{p['branch']}")
        stat = git(tmp, "diff", "--numstat", f"{p['base']}..{p['branch']}")
        adds = sum(int(l.split()[0]) for l in stat.splitlines())
        dels = sum(int(l.split()[1]) for l in stat.splitlines())
        sha = git(tmp, "rev-parse", "HEAD").strip()
        patches[p["n"]] = patch
        contents[p["n"]] = p["files"]
        review = p.get("review", "")
        prs.append(dict(
            kind=p.get("kind", "mine"),
            ws=p.get("ws"),
            pr=dict(
                number=p["n"], title=p["title"], url=f"https://github.com/{REPO}/pull/{p['n']}", body=p["body"],
                author=p["author"], draft=p.get("draft", False), head=p["branch"], base=p["base"], head_sha=sha,
                additions=adds, deletions=dels, files=len(stat.splitlines()),
                review_decision=review or ("REVIEW_REQUIRED" if not p.get("draft") else ""),
                mergeable=p.get("mergeable", "MERGEABLE"), checks=p.get("checks", "SUCCESS"),
                requested=p.get("requested", [VIEWER] if p.get("kind") == "requested" else []),
                approved_by=p.get("approved", []), changes_by=p.get("changes", []),
                waiting_threads=p.get("waiting", 0), updated_at=str(p["age"]), labels=[],
                reviews=[(r, "APPROVED") for r in p.get("approved", [])] + [(r, "CHANGES_REQUESTED") for r in p.get("changes", [])],
            ),
        ))

    briefs = {}
    for n, b in BRIEFS.items():
        sha = next(x["pr"]["head_sha"] for x in prs if x["pr"]["number"] == n)
        looks = [dict(path=path, line=line_of(contents[n], path, needle), note=note) for path, needle, note in b["looks"]]
        briefs[str(n)] = dict(summary=b["summary"], looks=looks, head_sha=sha, call=b["call"], why=b["why"])

    comments = {}
    for n, cs in REVIEW_COMMENTS.items():
        comments[str(n)] = [dict(id=c["id"], author=c["author"], body=c["body"], path=c["path"],
                                 line=line_of(contents[n], c["path"], c["at"]), original_line=line_of(contents[n], c["path"], c["at"]),
                                 reply_to=c.get("reply_to", 0), created_at=str(c["age"]), state="") for c in cs]
    conversation = {str(n): [dict(id=c["id"], author=c["author"], body=c["body"], path="", line=0, original_line=0, reply_to=0,
                                  created_at=str(c["age"]), state=c["state"]) for c in cs] for n, cs in CONVERSATION.items()}

    checks = {}
    for x in prs:
        state = x["pr"]["checks"]
        cs = []
        for name in CHECK_NAMES:
            st = {"SUCCESS": "pass", "PENDING": "pending", "FAILURE": "pass"}[state]
            summary = ""
            if state == "FAILURE" and name == "test (server)":
                st, summary = "fail", "1 test failed: webhooks.test.ts › deliver › marks a delivery delivered"
            if state == "PENDING" and name != "lint":
                st = "pending"
            cs.append(dict(name=name, state=st, url=f"https://github.com/{REPO}/actions/runs/{x['pr']['number']}", summary=summary))
        checks[str(x["pr"]["number"])] = cs

    catch_ups = {}
    for key, (tid, title, state) in WORKSTREAMS.items():
        c = CATCH_UPS.get(tid, {})
        catch_ups[tid] = dict(
            id=tid, title=title, url=f"https://ampcode.com/threads/{tid}", state=state, status=c.get("status"),
            waiting=c.get("waiting", False), updated="-15",
            you=dict(text=c["you"][0], at=str(c["you"][1])) if "you" in c else None,
            since=[dict(text=t, at=str(a)) for t, a in c.get("since", [])],
        )

    out = dict(
        repo=REPO, viewer=VIEWER, members=TEAM,
        sections=[dict(id="platform", name="Platform team", members=TEAM)],
        workstreams={k: dict(id=v[0], title=v[1], state=v[2]) for k, v in WORKSTREAMS.items()},
        prs=prs, patches={str(k): v for k, v in patches.items()}, briefs=briefs,
        comments=comments, conversation=conversation, checks=checks, catch_ups=catch_ups,
    )
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w") as f:
        json.dump(out, f, indent=1, ensure_ascii=False)
    print(f"wrote {OUT}: {len(prs)} PRs")


if __name__ == "__main__":
    main()
