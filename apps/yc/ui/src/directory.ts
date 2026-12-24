import {
  App,
  applyDocumentTheme,
  applyHostFonts,
  applyHostStyleVariables,
  type McpUiHostContext,
} from "@modelcontextprotocol/ext-apps";
import type { Tools } from "../crab.d.ts";
import "./directory.css";

type Batch = Tools["directory"]["result"]["batches"][number];
type Company = Tools["companies"]["result"]["companies"][number];
type Founder = Tools["founders"]["result"]["founders"][number];

// How many company pages one `read_pages` is asked for.
const PAGES = 8;

const find = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const search = find<HTMLInputElement>("search");
const picker = find<HTMLSelectElement>("batch");
const button = find<HTMLButtonElement>("refresh");
const status = find("status");
const list = find("companies");
const detail = find("company");

const app = new App({ name: "yc", version: "0.2.0" });

let companies: Company[] = [];
let open: string | undefined;
// Moved as another batch or company is asked for: an answer to an earlier one
// is dropped.
let listing = 0;
let showing = 0;

async function call<T extends keyof Tools>(
  name: T,
  args: Tools[T]["arguments"],
): Promise<Tools[T]["result"]> {
  const answer = await app.callServerTool({ name, arguments: args as Record<string, unknown> });
  if (answer.isError) {
    const block = answer.content.find((block) => block.type === "text");
    throw new Error(block?.type === "text" ? block.text : `${name} failed`);
  }
  return answer.structuredContent as Tools[T]["result"];
}

function say(text: string, error = false) {
  status.textContent = text;
  status.className = error ? "error" : "";
}

const failed = (why: unknown) => say(why instanceof Error ? why.message : String(why), true);
const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

function make<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className = "",
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const made = document.createElement(tag);
  made.className = className;
  made.append(...children);
  return made;
}

// A picture, or the room for one.
function picture(url: string, className: string): HTMLElement {
  if (!url) return make("span", className);
  const image = make("img", className);
  image.loading = "lazy";
  image.alt = "";
  image.src = url;
  return image;
}

// Links in a row, those without an address left out.
function links(...named: [string, string][]): HTMLElement {
  return make(
    "nav",
    "",
    ...named
      .filter(([, url]) => /^https?:\/\//.test(url))
      .map(([label, url]) => {
        const link = make("a", "", label);
        link.href = url;
        link.addEventListener("click", (event) => {
          event.preventDefault();
          app.openLink({ url }).catch(failed);
        });
        return link;
      }),
  );
}

function drawList() {
  const words = search.value.trim().toLowerCase();
  const shown = companies.filter(
    ({ name, one_liner }) =>
      name.toLowerCase().includes(words) || one_liner.toLowerCase().includes(words),
  );
  list.replaceChildren(
    ...shown.map((company) => {
      const row = make(
        "button",
        "",
        picture(company.logo, "logo"),
        make(
          "span",
          "",
          make("span", "name", company.name),
          make("span", "line", company.one_liner),
        ),
      );
      row.setAttribute("aria-current", String(company.slug === open));
      row.addEventListener("click", () => {
        open = company.slug;
        list.querySelector('[aria-current="true"]')?.setAttribute("aria-current", "false");
        row.setAttribute("aria-current", "true");
        show().catch(failed);
      });
      return make("li", "", row);
    }),
  );
}

function card(founder: Founder): HTMLElement {
  return make(
    "article",
    "",
    picture(founder.avatar, "face"),
    make(
      "div",
      "",
      make("h3", "", founder.name),
      make("p", "muted", founder.title),
      make("p", "", founder.bio),
      links(["LinkedIn", founder.linkedin], ["X", founder.x]),
    ),
  );
}

// The open company, and its founders once they are read.
async function show() {
  const asked = ++showing;
  const company = companies.find(({ slug }) => slug === open);
  if (!company) {
    detail.replaceChildren(make("p", "muted nothing", companies.length ? "Pick a company." : ""));
    return;
  }
  const { founders } = await call("founders", { company: company.slug });
  if (asked !== showing) return;
  const facts = [
    company.batch_name,
    [company.city, company.country].filter(Boolean).join(", "),
    company.year_founded && `founded ${company.year_founded}`,
    company.team_size && `${company.team_size} people`,
    company.status,
    company.industry,
    company.partner && `partner ${company.partner}`,
  ];
  detail.replaceChildren(
    make(
      "header",
      "",
      picture(company.logo, "logo"),
      make("div", "", make("h1", "", company.name), make("p", "", company.one_liner)),
    ),
    make("p", "muted", facts.filter(Boolean).join(" · ")),
    links([company.website, company.website], ["YC page", company.url]),
    make("h2", "", "Founders"),
    ...founders.map(card),
  );
  if (!founders.length) {
    detail.append(make("p", "muted", "None kept. Refreshing the batch reads its companies' pages."));
  }
  detail.scrollTop = 0;
}

async function load() {
  const asked = ++listing;
  const answer = await call("companies", { batch: picker.value });
  if (asked !== listing) return;
  companies = answer.companies;
  if (!companies.length && !button.disabled) {
    say("None kept for this batch yet. Refresh fetches them.");
  }
  drawList();
  await show();
}

async function refresh() {
  const batch = picker.value;
  const name = picker.selectedOptions[0]?.dataset.name ?? batch;
  const here = () => picker.value === batch;
  button.disabled = true;
  say(`${name}: reading the list`);
  try {
    const fetched = (await call("refresh", { batch })).companies;
    if (here()) {
      companies = fetched;
      drawList();
    }
    const missed: string[] = [];
    for (let at = 0; at < fetched.length; at += PAGES) {
      say(`${name}: ${at} of ${fetched.length} pages read`);
      const slugs = fetched.slice(at, at + PAGES).map(({ slug }) => slug);
      missed.push(...(await call("read_pages", { companies: slugs })).failed);
    }
    say(
      missed.length
        ? `${count(missed.length, "page", "pages")} failed: ${missed.join(", ")}`
        : `${name}: ${count(fetched.length, "company", "companies")} kept`,
      missed.length > 0,
    );
    if (here()) await load();
  } catch (why) {
    failed(why);
  } finally {
    button.disabled = false;
  }
}

async function begin(batches: Batch[]) {
  if (!batches.length) {
    say("Reading the list of batches");
    batches = (await call("update_batches", {})).batches;
    say("");
  }
  picker.replaceChildren(
    ...batches.map(({ slug, name, count }) => {
      const option = make("option", "", `${name} (${count})`);
      option.value = slug;
      option.dataset.name = name;
      return option;
    }),
  );
  picker.value = batches.find(({ count }) => count > 0)?.slug ?? "";
  button.disabled = false;
  await load();
}

function applyHost(context: McpUiHostContext) {
  if (context.theme) applyDocumentTheme(context.theme);
  if (context.styles?.variables) applyHostStyleVariables(context.styles.variables);
  if (context.styles?.css?.fonts) applyHostFonts(context.styles.css.fonts);
}

search.addEventListener("input", drawList);
button.addEventListener("click", refresh);
picker.addEventListener("change", () => {
  open = undefined;
  if (!button.disabled) say("");
  load().catch(failed);
});

app.ontoolresult = (result) => {
  if (result.isError) {
    failed("The directory could not be read.");
    return;
  }
  const { batches } = result.structuredContent as Tools["directory"]["result"];
  begin(batches).catch(failed);
};
app.onhostcontextchanged = applyHost;
app.onerror = console.error;

app.connect().then(() => {
  const context = app.getHostContext();
  if (context) applyHost(context);
});
