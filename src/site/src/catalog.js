const query = document.querySelector("#asset-query");
const choice = document.querySelector("#asset-choice");
const count = document.querySelector("#asset-count");
const result = document.querySelector("#asset-result");

async function loadCatalog() {
  const response = await fetch("/asset-index.json");
  if (!response.ok) throw new Error("Missing asset index");
  const { assets, evidence } = await response.json();

  function showCommands() {
    const id = choice.value;
    result.hidden = !id;
    if (!id) return;
    result.querySelector("code").textContent =
      `space3d assets show ${id}\nspace3d assets fetch ${id}\nspace3d assets verify`;
    result.querySelector("a").href = sources.get(id);
  }

  const sources = new Map(assets.map(([id, , , ref]) => [id, evidence[ref]]));
  const entries = assets.map(([id, author, format]) => ({
    id,
    label: `${id} · ${author} · ${format.toUpperCase()}`,
    search: `${id} ${author} ${format} ${format === "glb" ? "model" : "sound"}`.toLowerCase(),
  }));

  function search() {
    const term = query.value.toLowerCase().trim();
    const words = term.split(/\s+/);
    const matches = entries.filter((entry) => words.every((word) => entry.search.includes(word)));
    count.textContent = matches.length ? `(${matches.length.toLocaleString("en")} of ${entries.length.toLocaleString("en")})` : "— no matches. Try a shorter search.";
    choice.replaceChildren(...matches.map(({ label, id }) => new Option(label, id)));
    if (sources.has(term)) choice.value = term;
    choice.disabled = !matches.length;
    showCommands();
  }

  query.addEventListener("input", search);
  choice.addEventListener("change", showCommands);
  for (const example of document.querySelectorAll(".asset-samples button")) {
    example.addEventListener("click", () => {
      query.value = example.textContent;
      search();
    });
  }
  search();
  query.disabled = false;
  document.querySelector(".asset-samples").hidden = false;
}

loadCatalog().catch(() => {
  count.textContent = "— search unavailable. Use space3d assets search in your terminal.";
});
