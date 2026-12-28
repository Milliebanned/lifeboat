document.addEventListener("click", async e => {
  const b = e.target.closest(".cmd button,.copy"); if (!b) return;
  const code = b.parentElement.querySelector("code"), was = b.textContent;
  try { await navigator.clipboard.writeText(code.textContent.trim()); b.textContent = "Copied"; }
  catch { getSelection().selectAllChildren(code); b.textContent = "Selected"; }
  setTimeout(() => b.textContent = was === "Copied" || was === "Selected" ? "Copy" : was, 1400);
});
