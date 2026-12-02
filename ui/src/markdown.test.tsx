import { render, screen } from "@testing-library/react";
import {
  AssistantRuntimeProvider,
  TextMessagePartProvider,
  useLocalRuntime,
  type ChatModelAdapter,
} from "@assistant-ui/react";
import { describe, expect, it } from "vitest";
import { MarkdownText } from "./ChatPage";

const adapter: ChatModelAdapter = {
  async run() {
    return { content: [] };
  },
};

function Harness({ text }: { text: string }) {
  const runtime = useLocalRuntime(adapter);
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <TextMessagePartProvider text={text}>
        <MarkdownText />
      </TextMessagePartProvider>
    </AssistantRuntimeProvider>
  );
}

describe("MarkdownText", () => {
  it("renders emphasis, lists, and code", () => {
    render(
      <Harness
        text={
          "**live**\n\n- one\n- two\n\n`inline`\n\n```js\nconst x = 1;\n```"
        }
      />,
    );
    expect(screen.getByText("live").tagName).toBe("STRONG");
    expect(screen.getByRole("list")).toBeInTheDocument();
    expect(screen.getByText("inline").tagName).toBe("CODE");
    expect(screen.getByText(/const x = 1;/)).toBeInTheDocument();
  });

  it("does not execute raw HTML", () => {
    render(<Harness text={"<script>alert('x')</script>"} />);
    expect(document.querySelector("script")).toBeNull();
  });
});
