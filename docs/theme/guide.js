(() => {
    if (location.pathname.endsWith('/print.html')) return;

    const title = document.querySelector('.menu-title');
    const icon = document.querySelector('link[rel="icon"]');
    if (title && icon) {
        const mark = new Image();
        mark.src = icon.href;
        mark.alt = '';
        title.prepend(mark);
    }

    const labels = new Map([
        ['In the dashboard', 'Dashboard'],
        ['With piquelctl', 'CLI'],
        ['With the HTTP API', 'HTTP API'],
        ['From a manifest', 'Manifest'],
        ['From the manifest', 'Manifest'],
        ['In the manifest', 'Manifest'],
        ['In the configuration file', 'Configuration file'],
        ['On NixOS', 'NixOS'],
    ]);

    for (const first of document.querySelectorAll('main > h3')) {
        if (!['In the dashboard', 'In the configuration file'].includes(first.textContent)) continue;
        const headings = [first];
        let end = first.nextElementSibling;
        while (end && !end.matches('h1, h2')) {
            if (end.matches('h3')) {
                if (!labels.has(end.textContent)) break;
                headings.push(end);
            }
            end = end.nextElementSibling;
        }
        if (headings.length < 2) continue;

        const list = document.createElement('div');
        list.className = 'methods';
        list.setAttribute('role', 'tablist');
        list.setAttribute('aria-label', 'Choose a method');
        first.before(list);
        const panels = headings.map((heading, i) => {
            const panel = document.createElement('div');
            panel.className = 'method';
            panel.id = 'panel-' + heading.id;
            panel.tabIndex = 0;
            panel.setAttribute('role', 'tabpanel');
            heading.before(panel);
            heading.querySelector('a')?.setAttribute('tabindex', '-1');
            const stop = headings[i + 1] ?? end;
            while (panel.nextElementSibling !== stop) panel.append(panel.nextElementSibling);

            const tab = document.createElement('button');
            tab.type = 'button';
            tab.textContent = labels.get(heading.textContent);
            tab.id = 'tab-' + heading.id;
            tab.setAttribute('role', 'tab');
            tab.setAttribute('aria-controls', panel.id);
            panel.setAttribute('aria-labelledby', tab.id);
            list.append(tab);
            tab.onclick = () => select(i);
            tab.onkeydown = event => {
                const count = headings.length;
                const index = {
                    ArrowRight: (i + 1) % count,
                    ArrowLeft: (i + count - 1) % count,
                    Home: 0,
                    End: count - 1,
                }[event.key];
                if (typeof index !== 'number') return;
                event.stopPropagation();
                if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
                event.preventDefault();
                list.children[index].focus();
                select(index);
            };
            return panel;
        });

        function select(index) {
            panels.forEach((panel, i) => {
                const active = i === index;
                panel.hidden = !active;
                list.children[i].setAttribute('aria-selected', String(active));
                list.children[i].tabIndex = active ? 0 : -1;
            });
        }

        function reveal() {
            const target = document.querySelector(':target');
            const index = panels.findIndex(panel => panel.contains(target));
            if (index < 0) return;
            select(index);
            (target === headings[index] ? list : target).scrollIntoView();
        }

        select(0);
        window.addEventListener('load', () => requestAnimationFrame(reveal));
        window.addEventListener('hashchange', reveal);
    }
})();
