// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
{
  const drop = document.getElementById('drop');
  const input = document.getElementById('file');
  const list = document.getElementById('jobs');
  const max = Number(drop.dataset.max);
  const radios = [...document.querySelectorAll('input[name=profile]')];
  const fallback = document.getElementById('profile').dataset.default;
  let saved = null;
  try { saved = localStorage.getItem('vvfa-profile'); } catch (e) {}
  (radios.find(r => r.value === saved) || radios.find(r => r.value === fallback) || radios[0]).checked = true;
  radios.forEach(r => r.addEventListener('change', () => { try { localStorage.setItem('vvfa-profile', r.value); } catch (e) {} }));

  // A decorative waveform for the drop zone.
  let d = 'M0 28';
  for (let x = 0; x <= 420; x += 3) d += ` L${x} ${(28 + Math.sin(x / 9) * Math.sin(x / 47) * 22).toFixed(1)}`;
  document.getElementById('wavepath').setAttribute('d', d);

  const size = n => n >= 1048576 ? (n / 1048576).toFixed(2) + ' MiB' : (n / 1024).toFixed(0) + ' KiB';
  const queue = [];
  let busy = false;

  const row = file => {
    const li = document.createElement('li');
    const name = document.createElement('span'); name.className = 'name'; name.textContent = file.name;
    const action = document.createElement('span'); action.textContent = 'Waiting';
    const bar = document.createElement('div'); bar.className = 'bar'; bar.append(document.createElement('i'));
    const meta = document.createElement('span'); meta.className = 'meta'; meta.textContent = size(file.size);
    li.append(name, action, bar, meta);
    list.prepend(li);
    return { li, action, fill: bar.firstChild, meta };
  };

  const fail = (job, message) => {
    job.action.className = 'err'; job.action.textContent = 'Not converted';
    job.meta.textContent = message; job.fill.style.width = '0';
  };

  const run = () => {
    if (busy || !queue.length) return;
    busy = true;
    const { file, job } = queue.shift();
    const profile = radios.find(r => r.checked).value;
    const xhr = new XMLHttpRequest();
    xhr.open('POST', `/convert?profile=${encodeURIComponent(profile)}&name=${encodeURIComponent(file.name)}`);
    xhr.responseType = 'blob';
    job.action.textContent = 'Uploading';
    xhr.upload.onprogress = e => { if (e.lengthComputable) job.fill.style.width = (80 * e.loaded / e.total).toFixed(1) + '%'; };
    xhr.upload.onload = () => { job.action.textContent = 'Encoding and verifying'; job.fill.style.width = '85%'; };
    xhr.onerror = () => { fail(job, 'The connection failed. Check the file size limit and try again.'); busy = false; run(); };
    xhr.onload = async () => {
      if (xhr.status !== 200) {
        fail(job, (await xhr.response.text()).trim() || `Server error ${xhr.status}`);
      } else {
        const h = k => xhr.getResponseHeader('X-VVFA-' + k) || '';
        const blob = xhr.response;
        const pcm = Number(h('PCM-Bytes'));
        const disposition = xhr.getResponseHeader('Content-Disposition') || '';
        const a = document.createElement('a');
        a.className = 'btn'; a.href = URL.createObjectURL(blob);
        a.download = (disposition.match(/filename="([^"]+)"/) || [])[1] || 'audio.vvfa';
        a.textContent = 'Download ' + a.download;
        job.action.replaceWith(a);
        job.fill.style.width = '100%';
        const seconds = Number(h('Frames')) / Number(h('Rate'));
        job.meta.textContent = '';
        const ok = document.createElement('span'); ok.className = 'ok';
        ok.textContent = h('Verified') === 'exact' ? 'Verified exact. ' : '';
        job.meta.append(ok, `${size(blob.size)} from ${size(file.size)} ${h('Source-Codec')} · ` +
          `${pcm ? (100 * blob.size / pcm).toFixed(1) + '% of PCM · ' : ''}` +
          `${h('Channels')} ch, ${Number(h('Rate')) / 1000} kHz, ${h('Source-Bits')}-bit${h('Format') === 'F32Bits' ? ' float' : ''}, ` +
          `${seconds.toFixed(1)} s · ${h('Profile')} encode ${(Number(h('Encode-Ms')) / 1000).toFixed(1)} s`);
      }
      busy = false; run();
    };
    xhr.send(file);
  };

  const add = files => {
    for (const file of files) {
      const job = row(file);
      if (file.size > max) { fail(job, `Larger than the ${size(max)} upload limit.`); continue; }
      if (!file.size) { fail(job, 'The file is empty.'); continue; }
      queue.push({ file, job });
    }
    run();
  };

  drop.addEventListener('click', () => input.click());
  drop.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); input.click(); } });
  input.addEventListener('change', () => { add(input.files); input.value = ''; });
  ['dragenter', 'dragover'].forEach(t => drop.addEventListener(t, e => { e.preventDefault(); drop.classList.add('over'); }));
  ['dragleave', 'drop'].forEach(t => drop.addEventListener(t, e => { e.preventDefault(); drop.classList.remove('over'); }));
  drop.addEventListener('drop', e => add(e.dataTransfer.files));
}
