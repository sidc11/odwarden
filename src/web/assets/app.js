// Small helpers for the pages. Everything else works without them.
'use strict';
{
  const root = document.documentElement;

  // Theme: the server reads the cookie, so the next page is right at once.
  const theme = document.getElementById('theme');
  theme.hidden = false;
  theme.addEventListener('change', () => {
    if (theme.value) root.dataset.theme = theme.value;
    else delete root.dataset.theme;
    const age = theme.value ? 31536000 : 0;
    document.cookie = `odwarden-theme=${theme.value}; Path=/; Max-Age=${age}; SameSite=Lax`;
    draw();
  });
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => draw());

  // Copy buttons. The text is in a hidden element of the page.
  document.addEventListener('click', async (event) => {
    const button = event.target.closest('[data-copy]');
    if (!button) return;
    const text = document.getElementById(button.dataset.copy).textContent;
    const label = (button.dataset.label ??= button.textContent);
    try {
      await navigator.clipboard.writeText(text);
      button.textContent = 'Copied';
    } catch {
      button.textContent = 'Copying is not allowed here';
    }
    document.getElementById('status').textContent = button.textContent;
    setTimeout(() => { button.textContent = label; }, 2000);
  });

  // A link to a part of the help opens it.
  const reveal = () => {
    const part = document.getElementById(decodeURIComponent(location.hash.slice(1)));
    if (part instanceof HTMLDetailsElement) {
      part.hidden = false;
      part.open = true;
      part.scrollIntoView();
    }
  };
  addEventListener('hashchange', reveal);
  reveal();

  // Search in the help.
  const search = document.getElementById('search');
  if (search) {
    const parts = [...document.querySelectorAll('[data-part]')];
    const texts = parts.map((part) => part.textContent.toLowerCase());
    search.closest('label').hidden = false;
    search.addEventListener('input', () => {
      const words = search.value.toLowerCase().split(/\s+/).filter(Boolean);
      let found = 0;
      parts.forEach((part, index) => {
        part.hidden = !words.every((word) => texts[index].includes(word));
        found += part.hidden ? 0 : 1;
      });
      for (const group of document.querySelectorAll('[data-group]')) {
        group.hidden = !group.querySelector('[data-part]:not([hidden])');
      }
      document.getElementById('found').textContent =
        words.length ? `${found} of ${parts.length} parts found` : '';
    });
  }

  // Charts: they show the numbers of a table on the same page.
  const colour = (name) => {
    const probe = document.createElement('i');
    probe.style.color = `var(--${name})`;
    document.body.append(probe);
    const value = getComputedStyle(probe).color;
    probe.remove();
    return value;
  };
  let plots = [];
  function draw() {
    plots.forEach((plot) => plot.destroy());
    plots = [...document.querySelectorAll('.chart')].map((place) => {
      const rows = [...document.querySelectorAll(`#${place.dataset.table} tbody tr[data-day]`)];
      const column = place.dataset.value;
      const points = rows
        .map((row) => [new Date(`${row.dataset.day}T00:00`) / 1000, Number(row.dataset[column])])
        .sort((a, b) => a[0] - b[0]);
      const show = (value) => column === 'cost'
        ? `$${value.toFixed(value < 10 ? 2 : 0)}` : value.toLocaleString('en-US');
      const tip = document.createElement('div');
      tip.className = 'tip';
      tip.hidden = true;
      const axis = {
        stroke: colour('muted'),
        font: '13px sans-serif',
        ticks: { stroke: colour('line'), width: 1 },
      };
      const today = new Date();
      today.setHours(0, 0, 0, 0);
      const first = new Date(today);
      first.setDate(first.getDate() - Number(place.dataset.days) + 1);
      const plot = new uPlot({
        width: place.clientWidth,
        height: 220,
        legend: { show: false },
        cursor: { y: false, drag: { x: false, y: false }, points: { show: false } },
        scales: {
          x: { range: [first / 1000 - 43200, today / 1000 + 43200] },
          y: { range: (_, low, high) => [0, (high || 1) * 1.1] },
        },
        axes: [
          { ...axis, grid: { show: false }, values: (_, times) => times.map((time) =>
            new Date(time * 1000).toLocaleDateString('en-US', { month: 'short', day: 'numeric' })),
          incrs: [1, 2, 3, 7, 14, 28, 56].map((days) => days * 86400), space: 60 },
          { ...axis, size: 74, grid: { stroke: colour('line'), width: 1 },
            values: (_, values) => values.map(show) },
        ],
        series: [{}, {
          fill: colour('brand'),
          stroke: colour('brand'),
          width: 0,
          points: { show: false },
          paths: uPlot.paths.bars({ size: [0.7, 24], radius: [0.2, 0] }),
        }],
        hooks: { setCursor: [(plot) => {
          const { idx, left } = plot.cursor;
          tip.hidden = idx == null || left < 0;
          if (tip.hidden) return;
          const day = new Date(points[idx][0] * 1000);
          tip.textContent =
            `${day.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })}: ${show(points[idx][1])}`;
          const x = plot.valToPos(points[idx][0], 'x') + plot.bbox.left / devicePixelRatio;
          tip.style.left = `${Math.min(x, place.clientWidth - tip.offsetWidth)}px`;
        }] },
      }, [points.map((point) => point[0]), points.map((point) => point[1])], place);
      place.append(tip);
      return { destroy: () => { plot.destroy(); tip.remove(); }, plot, place };
    });
  }
  draw();
  addEventListener('resize', () => plots.forEach(({ plot, place }) =>
    plot.setSize({ width: place.clientWidth, height: 220 })));
}
