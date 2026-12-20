import { GM_INSTRUMENTS, type PartSummary } from '../types/models';

export function renderPartsList(
  container: HTMLElement,
  parts: PartSummary[],
  onChange: (part: PartSummary, audioDirty: boolean) => void
): void {
  container.innerHTML = '';
  if (parts.length === 0) {
    const empty = document.createElement('p');
    empty.className = 'parts-empty';
    empty.textContent = 'No instruments found in this score.';
    container.appendChild(empty);
    return;
  }

  for (const part of parts) {
    const card = document.createElement('div');
    card.className = 'part-card';

    const top = document.createElement('div');
    top.className = 'part-card-top';

    const title = document.createElement('div');
    title.className = 'part-title';
    const nameEl = document.createElement('strong');
    nameEl.textContent = part.name;
    const subEl = document.createElement('span');
    subEl.textContent = part.is_percussion
      ? 'Percussion · Ch. 10'
      : `${part.staff_count} ${part.staff_count === 1 ? 'staff' : 'staves'}`;
    title.append(nameEl, subEl);

    const toggles = document.createElement('div');
    toggles.className = 'part-toggles';

    const visBtn = document.createElement('button');
    visBtn.type = 'button';
    visBtn.id = `part-vis-${part.index}`;
    visBtn.className = `chip-toggle ${part.visible ? '' : 'active'}`;
    visBtn.textContent = part.visible ? 'Shown' : 'Hidden';
    visBtn.addEventListener('click', () => {
      part.visible = !part.visible;
      visBtn.textContent = part.visible ? 'Shown' : 'Hidden';
      visBtn.classList.toggle('active', !part.visible);
      onChange(part, false);
    });

    const muteBtn = document.createElement('button');
    muteBtn.type = 'button';
    muteBtn.id = `part-mute-${part.index}`;
    muteBtn.className = `chip-toggle ${part.muted ? 'active' : ''}`;
    muteBtn.textContent = part.muted ? 'Muted' : 'Audio';
    muteBtn.addEventListener('click', () => {
      part.muted = !part.muted;
      muteBtn.textContent = part.muted ? 'Muted' : 'Audio';
      muteBtn.classList.toggle('active', part.muted);
      onChange(part, true);
    });

    toggles.append(visBtn, muteBtn);
    top.append(title, toggles);
    card.appendChild(top);

    if (!part.is_percussion) {
      const sel = document.createElement('select');
      sel.className = 'select-input';
      sel.id = `part-prog-${part.index}`;
      sel.style.height = '32px';
      sel.style.fontSize = '12px';
      GM_INSTRUMENTS.forEach((instName, idx) => {
        const opt = document.createElement('option');
        opt.value = String(idx);
        opt.textContent = `${String(idx + 1).padStart(3, '0')} · ${instName}`;
        if (idx === part.gm_program) opt.selected = true;
        sel.appendChild(opt);
      });
      sel.addEventListener('change', () => {
        part.gm_program = Number(sel.value);
        onChange(part, true);
      });
      card.appendChild(sel);
    }

    const volRow = document.createElement('div');
    volRow.className = 'part-vol-row';
    const volLabel = document.createElement('span');
    volLabel.textContent = 'Vol';
    const volInput = document.createElement('input');
    volInput.type = 'range';
    volInput.id = `part-vol-${part.index}`;
    volInput.min = '0';
    volInput.max = '1.3';
    volInput.step = '0.02';
    volInput.value = String(part.volume);
    const volVal = document.createElement('span');
    volVal.className = 'mono';
    volVal.textContent = `${Math.round(part.volume * 100)}%`;

    volInput.addEventListener('input', () => {
      part.volume = Number(volInput.value);
      volVal.textContent = `${Math.round(part.volume * 100)}%`;
      onChange(part, true);
    });

    volRow.append(volLabel, volInput, volVal);
    card.appendChild(volRow);

    container.appendChild(card);
  }
}
