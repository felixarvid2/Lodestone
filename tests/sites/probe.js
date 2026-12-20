() => {
    const text = node => (node.textContent || "").trim().replace(/\s+/g, " ").slice(0, 100);
    const heading = document.querySelector("h1") || document.querySelector("h2") ||
                    document.querySelector("p");
    const result = {title: document.title.trim(), heading: heading ? text(heading) : ""};
    if (heading) {
        const rect = heading.getBoundingClientRect();
        result.box = rect.width > 0 && rect.height > 0 && rect.left < 800 && rect.right > 0;
    }
    const links = Array.from(document.querySelectorAll("a[href]"));
    result.link = links.some(a => {
        const r = a.getBoundingClientRect();
        return r.width > 0 && r.height > 0 && r.right > 0 && r.left < 800;
    });
    const target = links.find(a => /^\/\d{3}\.html$/.test(a.getAttribute("href")) &&
                            a.getAttribute("href") !== location.pathname &&
                            !a.closest("[inert]") && !a.hasAttribute("download") &&
                            a.getBoundingClientRect().width > 0 && a.getBoundingClientRect().height > 0);
    if (target) result.target = target.getAttribute("href");

    function check(name, run) {
        try {
            result[name] = run();
        } catch (error) {
            // A broken control must not erase the other measurements.
            result[name] = String(error);
        }
    }
    const field = document.querySelector('form input[name][type="search"], form input[name][type="text"]');
    if (field && !field.disabled) check("form", () => {
        field.value = "lodestone";
        return new FormData(field.form).get(field.name) === "lodestone";
    });
    const checkbox = document.querySelector('input[type="checkbox"]:not([disabled])');
    if (checkbox) check("checkbox", () => {
        const before = checkbox.checked;
        let changed = false;
        checkbox.addEventListener("change", () => { changed = true; });
        checkbox.click();
        const toggled = changed && checkbox.checked !== before;
        checkbox.click();
        return toggled && checkbox.checked === before;
    });
    if (document.getElementById("search_menubutton")) check("search", () => {
        const menu = document.getElementById("searchmenu");
        const trigger = document.querySelector("#search_menubutton a");
        trigger.click();
        const opened = menu.style.display === "block";
        trigger.click();
        return opened && menu.style.display === "none";
    });
    window.scrollTo({top: 240, behavior: "instant"});
    return result;
}
