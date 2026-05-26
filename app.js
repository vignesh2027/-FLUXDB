// FluxDB Landing Page — Interactive JavaScript

(function () {
  'use strict';

  // ===== Tab switching =====
  const tabs = document.querySelectorAll('.tab');
  const panels = document.querySelectorAll('.tab-panel');

  tabs.forEach(tab => {
    tab.addEventListener('click', () => {
      const target = tab.dataset.tab;

      tabs.forEach(t => t.classList.remove('active'));
      panels.forEach(p => p.classList.remove('active'));

      tab.classList.add('active');
      const panel = document.getElementById('tab-' + target);
      if (panel) panel.classList.add('active');
    });
  });

  // ===== Smooth scroll for nav links =====
  document.querySelectorAll('a[href^="#"]').forEach(a => {
    a.addEventListener('click', e => {
      const id = a.getAttribute('href').slice(1);
      const target = document.getElementById(id);
      if (target) {
        e.preventDefault();
        target.scrollIntoView({ behavior: 'smooth', block: 'start' });
      }
    });
  });

  // ===== Animated counters on scroll =====
  function animateValue(el, start, end, duration, suffix) {
    const startTime = performance.now();
    function update(now) {
      const elapsed = now - startTime;
      const progress = Math.min(elapsed / duration, 1);
      const ease = 1 - Math.pow(1 - progress, 3);
      const value = Math.floor(start + (end - start) * ease);
      el.textContent = value.toLocaleString() + (suffix || '');
      if (progress < 1) requestAnimationFrame(update);
    }
    requestAnimationFrame(update);
  }

  const statsObserver = new IntersectionObserver((entries) => {
    entries.forEach(entry => {
      if (entry.isIntersecting) {
        statsObserver.unobserve(entry.target);
        const statNums = entry.target.querySelectorAll('.stat-num');
        // Animate bar widths too
        entry.target.querySelectorAll('.bench-bar').forEach(bar => {
          const targetWidth = bar.style.width;
          bar.style.width = '0';
          setTimeout(() => {
            bar.style.transition = 'width 1s cubic-bezier(0.16, 1, 0.3, 1)';
            bar.style.width = targetWidth;
          }, 200);
        });
      }
    });
  }, { threshold: 0.2 });

  const heroStats = document.querySelector('.hero-stats');
  if (heroStats) statsObserver.observe(heroStats);

  const benchSection = document.querySelector('#benchmarks');
  if (benchSection) statsObserver.observe(benchSection);

  // ===== Nav highlight on scroll =====
  const sections = document.querySelectorAll('section[id]');
  const navLinks = document.querySelectorAll('.nav-links a[href^="#"]');

  const scrollObserver = new IntersectionObserver((entries) => {
    entries.forEach(entry => {
      if (entry.isIntersecting) {
        const id = entry.target.id;
        navLinks.forEach(link => {
          link.style.color = link.getAttribute('href') === '#' + id
            ? 'var(--accent)'
            : '';
        });
      }
    });
  }, { rootMargin: '-40% 0px -55% 0px' });

  sections.forEach(s => scrollObserver.observe(s));

  // ===== Terminal typewriter effect =====
  const lines = document.querySelectorAll('.terminal-body .cmd');
  lines.forEach((line, i) => {
    const text = line.textContent;
    line.textContent = '';
    let j = 0;
    function type() {
      if (j < text.length) {
        line.textContent += text[j++];
        setTimeout(type, 18 + Math.random() * 8);
      }
    }
    setTimeout(type, i * 800 + 400);
  });

  // ===== Copy code blocks on click =====
  document.querySelectorAll('pre code').forEach(code => {
    const pre = code.closest('pre');
    if (!pre) return;
    pre.style.position = 'relative';
    pre.style.cursor = 'pointer';
    pre.title = 'Click to copy';

    pre.addEventListener('click', () => {
      navigator.clipboard?.writeText(code.textContent).then(() => {
        const btn = document.createElement('span');
        btn.textContent = 'Copied!';
        btn.style.cssText = 'position:absolute;top:12px;right:12px;background:var(--accent);color:#fff;font-size:0.75rem;font-weight:700;padding:3px 10px;border-radius:6px;font-family:Inter,sans-serif';
        pre.appendChild(btn);
        setTimeout(() => btn.remove(), 1800);
      });
    });
  });
})();
