import { createFileRoute } from "@tanstack/react-router"
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@workspace/ui/components/card"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@workspace/ui/components/tabs"

import { CopyField } from "@/components/copy-field"
import { PageHeader } from "@/components/page-header"
import { docsUrl } from "@/lib/docs"
import { useTeam } from "@/lib/team"

export const Route = createFileRoute("/console/assistants")({
  head: () => ({ meta: [{ title: "AI assistants · Dart on Demand" }] }),
  component: Assistants,
})

const server = { type: "stdio", command: "dod", args: ["mcp"] }

/** How each assistant gets the MCP server: a command, or JSON in a file. */
const assistants = [
  {
    id: "claude",
    name: "Claude Code",
    how: "Run this in a terminal:",
    value: "claude mcp add --scope user dod -- dod mcp",
  },
  {
    id: "codex",
    name: "Codex",
    how: "Run this in a terminal:",
    value: "codex mcp add dod -- dod mcp",
  },
  {
    id: "cursor",
    name: "Cursor",
    how: "Put this in ~/.cursor/mcp.json:",
    value: JSON.stringify({ mcpServers: { dod: server } }),
  },
  {
    id: "vscode",
    name: "VS Code",
    how: "Put this in .vscode/mcp.json in your project:",
    value: JSON.stringify({ servers: { dod: server } }),
  },
] as const

function Assistants() {
  const { team } = useTeam()
  const origin = window.location.origin

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title="AI assistants"
        description="Let an AI assistant create, convert, deploy and look after your apps."
      />
      <Card>
        <CardHeader>
          <CardTitle>1. Add the MCP server</CardTitle>
          <CardDescription>
            It gives the assistant everything <code className="font-mono">dod</code> does. You need{" "}
            <a href={docsUrl("cli")} className="underline underline-offset-4">
              dod on your computer
            </a>
            , in a version that knows <code className="font-mono">dod mcp</code>.
          </CardDescription>
        </CardHeader>
        <CardContent>
          <Tabs defaultValue="claude">
            <TabsList aria-label="Assistant">
              {assistants.map((a) => (
                <TabsTrigger key={a.id} value={a.id}>
                  {a.name}
                </TabsTrigger>
              ))}
            </TabsList>
            {assistants.map((a) => (
              <TabsContent key={a.id} value={a.id}>
                <div className="flex flex-col gap-2 pt-2">
                  <p className="text-muted-foreground">{a.how}</p>
                  <CopyField value={a.value} label={`MCP server for ${a.name}`} />
                </div>
              </TabsContent>
            ))}
          </Tabs>
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>2. Add the skill</CardTitle>
          <CardDescription>
            It teaches the assistant how to make a new app, convert an existing one and use each
            feature. The command needs Node.js.
          </CardDescription>
        </CardHeader>
        <CardContent>
          <CopyField value="npx skills add ishafiul/dart_on_demand -g" label="Skill command" />
        </CardContent>
      </Card>
      <Card>
        <CardHeader>
          <CardTitle>3. Restart the assistant and ask</CardTitle>
          <CardDescription>
            It opens your browser to sign in, so it never sees your password. After that it acts as
            you. Don&apos;t paste secrets into the chat: set them in an app&apos;s settings here.
          </CardDescription>
        </CardHeader>
        <CardContent>
          <CopyField
            value={`Set up dod for ${origin} and deploy this project${team ? ` to the team ${team}` : ""}.`}
            label="First request"
          />
        </CardContent>
      </Card>
      <p className="text-sm text-muted-foreground">
        <a href={docsUrl("ai")} className="underline underline-offset-4">
          Other assistants, and what an assistant may do
        </a>
      </p>
    </div>
  )
}
