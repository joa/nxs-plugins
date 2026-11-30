// The three drums' icons, drawn in their lane's colour (currentColor) on a 24-unit
// grid: a platform boot (BOOTS), a crossed harness (AND), a cat's head (CATS).
// Inlined by the packer; `fill` turns every <svg data-icon="..."> into its icon.
;(() => {
  "use strict"
  const PATHS = {
    // A boot with a tall platform sole and a buckle.
    boot: '<path d="M7 2 H13 V12 L19 14.5 C21 15.2 21.5 16.5 21.5 18 H3.5 V2 Z" fill="currentColor"/>' +
      '<rect x="3" y="18.6" width="19" height="3.6" rx="1" fill="currentColor" opacity="0.55"/>' +
      '<rect x="5" y="8.5" width="6" height="1.8" fill="#000" opacity="0.5"/>',
    // Two crossed straps with a ring where they meet.
    harness: '<path d="M4 3 L20 21 M20 3 L4 21" stroke="currentColor" stroke-width="3.4" stroke-linecap="round" fill="none"/>' +
      '<circle cx="12" cy="12" r="3.6" fill="none" stroke="currentColor" stroke-width="2.2"/>',
    // A cat's head with pointed ears and dark shades.
    cat: '<path d="M3 21 V4 L8.5 8.5 H15.5 L21 4 V21 Z" fill="currentColor"/>' +
      '<rect x="5" y="11" width="14" height="3.2" fill="#000" opacity="0.75"/>' +
      '<path d="M11 17 H13 L12 18.2 Z" fill="#000" opacity="0.6"/>',
  }

  function fill(root) {
    for (const svg of root.querySelectorAll("svg[data-icon]")) {
      svg.setAttribute("viewBox", "0 0 24 24")
      svg.setAttribute("aria-hidden", "true")
      svg.innerHTML = PATHS[svg.dataset.icon] ?? ""
    }
  }

  window.BootsIcons = { fill, PATHS }
})()
