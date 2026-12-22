import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

const OUT_DIR = path.resolve(process.cwd(), 'public/samples');
fs.mkdirSync(OUT_DIR, { recursive: true });

// Minimal pure-Node CRC32 + ZIP writer (deflate level 6)
const CRC_TABLE = new Uint32Array(256);
for (let i = 0; i < 256; i++) {
  let c = i;
  for (let k = 0; k < 8; k++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
  CRC_TABLE[i] = c >>> 0;
}
function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}
function writeZip(files) {
  const localParts = [];
  const centralParts = [];
  let offset = 0;
  for (const [name, content] of files) {
    const nameBuf = Buffer.from(name, 'utf8');
    const rawBuf = Buffer.isBuffer(content) ? content : Buffer.from(content, 'utf8');
    const compBuf = zlib.deflateRawSync(rawBuf, { level: 6 });
    const crc = crc32(rawBuf);

    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0);
    lh.writeUInt16LE(20, 4);
    lh.writeUInt16LE(0, 6);
    lh.writeUInt16LE(8, 8);
    lh.writeUInt16LE(0, 10);
    lh.writeUInt16LE(0, 12);
    lh.writeUInt32LE(crc, 14);
    lh.writeUInt32LE(compBuf.length, 18);
    lh.writeUInt32LE(rawBuf.length, 22);
    lh.writeUInt16LE(nameBuf.length, 26);
    lh.writeUInt16LE(0, 28);
    localParts.push(lh, nameBuf, compBuf);

    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0);
    ch.writeUInt16LE(20, 4);
    ch.writeUInt16LE(20, 6);
    ch.writeUInt16LE(0, 8);
    ch.writeUInt16LE(8, 10);
    ch.writeUInt16LE(0, 12);
    ch.writeUInt16LE(0, 14);
    ch.writeUInt32LE(crc, 16);
    ch.writeUInt32LE(compBuf.length, 20);
    ch.writeUInt32LE(rawBuf.length, 24);
    ch.writeUInt16LE(nameBuf.length, 28);
    ch.writeUInt16LE(0, 30);
    ch.writeUInt16LE(0, 32);
    ch.writeUInt16LE(0, 34);
    ch.writeUInt16LE(0, 36);
    ch.writeUInt32LE(0, 38);
    ch.writeUInt32LE(offset, 42);
    centralParts.push(ch, nameBuf);

    offset += lh.length + nameBuf.length + compBuf.length;
  }
  const cdSize = centralParts.reduce((s, b) => s + b.length, 0);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(files.length, 8);
  eocd.writeUInt16LE(files.length, 10);
  eocd.writeUInt32LE(cdSize, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);
  return Buffer.concat([...localParts, ...centralParts, eocd]);
}

function saveMscz(filename, scoreName, xml) {
  const container = `<?xml version="1.0" encoding="UTF-8"?>
<container>
  <rootfiles>
    <rootfile full-path="${scoreName}.mscx"/>
  </rootfiles>
</container>`;
  const zip = writeZip([
    ['META-INF/container.xml', container],
    [`${scoreName}.mscx`, xml],
  ]);
  const fullPath = path.join(OUT_DIR, filename);
  fs.writeFileSync(fullPath, zip);
  console.log(`Generated ${fullPath} (${zip.length} bytes)`);
}

// Helper for MuseScore XML events
const TPC = {
  C: 14, 'C#': 21, Db: 9, D: 16, 'D#': 23, Eb: 11, E: 18, F: 13,
  'F#': 20, Gb: 8, G: 15, 'G#': 22, Ab: 10, A: 17, 'A#': 24, Bb: 12, B: 19,
};
const SEMI = {
  C: 0, 'C#': 1, Db: 1, D: 2, 'D#': 3, Eb: 3, E: 4, F: 5,
  'F#': 6, Gb: 6, G: 7, 'G#': 8, Ab: 8, A: 9, 'A#': 10, Bb: 10, B: 11,
};

function noteXml(name, tie = '') {
  const m = /^([A-G][b#]?)(-?\d)$/.exec(name);
  if (!m) throw new Error(`Bad note: ${name}`);
  const pc = m[1];
  const oct = parseInt(m[2], 10);
  const pitch = (oct + 1) * 12 + SEMI[pc];
  const tpc = TPC[pc];
  const spanner = tie === 'start'
    ? '<Spanner type="Tie"><Tie/></Spanner>'
    : tie === 'stop'
      ? '<Spanner type="Tie"><prev/></Spanner>'
      : tie === 'both'
        ? '<Spanner type="Tie"><prev/></Spanner><Spanner type="Tie"><Tie/></Spanner>'
        : '';
  return `<Note>${spanner}<pitch>${pitch}</pitch><tpc>${tpc}</tpc></Note>`;
}

function drumNote(pitch, cross = false) {
  return `<Note><pitch>${pitch}</pitch>${cross ? '<head>cross</head>' : ''}</Note>`;
}

function chord(dur, notes, dots = 0, arts = []) {
  const ns = Array.isArray(notes) ? notes : [notes];
  const dotsTag = dots > 0 ? `<dots>${dots}</dots>` : '';
  const artsTag = arts.map((a) => `<Articulation><subtype>${a}</subtype></Articulation>`).join('');
  const body = ns.map((n) => (typeof n === 'number' ? drumNote(n, [42, 44, 46, 49, 51].includes(n)) : n.startsWith('<Note') ? n : noteXml(n))).join('');
  return `<Chord>${dotsTag}<durationType>${dur}</durationType>${artsTag}${body}</Chord>`;
}

const dyn = (sub) => `<Dynamic><subtype>${sub}</subtype></Dynamic>`;
const tempo = (bpm) => `<Tempo><tempo>${(bpm / 60).toFixed(4)}</tempo></Tempo>`;
const slurStart = () => `<Spanner type="Slur"><Slur/><next><location><fractions>1/2</fractions></location></next></Spanner>`;
const slurEnd = () => `<Spanner type="Slur"><prev><location><fractions>-1/2</fractions></location></prev></Spanner>`;
const hairpinStart = (isCresc) => `<Spanner type="HairPin"><HairPin><subtype>${isCresc ? 0 : 1}</subtype></HairPin><next><location><measures>1</measures></location></next></Spanner>`;
const hairpinEnd = () => `<Spanner type="HairPin"><prev><location><measures>-1</measures></location></prev></Spanner>`;

function rest(dur, dots = 0) {
  const dotsTag = dots > 0 ? `<dots>${dots}</dots>` : '';
  return `<Rest>${dotsTag}<durationType>${dur}</durationType></Rest>`;
}

function m(body) {
  return `<Measure><voice>${body}</voice></Measure>`;
}

// =========================================================================
// 1. Spring Chamber Trio (Piano 2-staff + Violin + Cello, G major, 3/4, 112 BPM, 16 measures)
// =========================================================================
function buildChamberTrio() {
  const bpm = (112 / 60).toFixed(4);
  const header0 = `<KeySig><concertKey>1</concertKey></KeySig><TimeSig><sigN>3</sigN><sigD>4</sigD></TimeSig>`;

  const violinMeasures = [
    `${header0}<Tempo><tempo>${bpm}</tempo></Tempo><Dynamic><subtype>mf</subtype></Dynamic>${chord('quarter', 'G5')}${chord('eighth', 'F#5')}${chord('eighth', 'G5')}${chord('quarter', 'D5')}`,
    `${chord('half', 'B4')}${chord('quarter', 'C5')}`,
    `${chord('quarter', 'D5')}${chord('eighth', 'E5')}${chord('eighth', 'D5')}${chord('quarter', 'C5')}`,
    `${chord('half', noteXml('B4', 'start'))}${chord('quarter', noteXml('B4', 'stop'))}`,
    `${chord('quarter', 'E5')}${chord('eighth', 'F#5')}${chord('eighth', 'G5')}${chord('quarter', 'A5')}`,
    `${chord('quarter', 'G5', 1)}${chord('eighth', 'F#5')}${chord('quarter', 'E5')}`,
    `${chord('quarter', 'D5')}${chord('eighth', 'C5')}${chord('eighth', 'B4')}${chord('quarter', 'A4')}`,
    `${chord('half', 'B4', 1)}`,
    `<Dynamic><subtype>f</subtype></Dynamic>${chord('quarter', 'G5')}${chord('eighth', 'A5')}${chord('eighth', 'B5')}${chord('quarter', 'A5')}`,
    `${chord('quarter', 'G5')}${chord('quarter', 'F#5')}${chord('quarter', 'E5')}`,
    `${chord('quarter', 'F#5')}${chord('eighth', 'G5')}${chord('eighth', 'A5')}${chord('quarter', 'D5')}`,
    `${chord('half', 'E5')}${chord('quarter', 'D5')}`,
    `<Dynamic><subtype>mp</subtype></Dynamic>${chord('quarter', 'C5')}${chord('eighth', 'D5')}${chord('eighth', 'E5')}${chord('quarter', 'C5')}`,
    `${chord('quarter', 'B4')}${chord('eighth', 'C5')}${chord('eighth', 'D5')}${chord('quarter', 'G4')}`,
    `${chord('quarter', 'A4')}${chord('quarter', 'B4')}${chord('quarter', 'C5')}`,
    `${chord('half', 'G5', 1)}`,
  ];

  const celloMeasures = [
    `${header0}<Dynamic><subtype>mp</subtype></Dynamic>${chord('half', 'G3', 1)}`,
    `${chord('half', 'E3')}${chord('quarter', 'F#3')}`,
    `${chord('half', 'G3')}${chord('quarter', 'A3')}`,
    `${chord('half', 'G3', 1)}`,
    `${chord('quarter', 'C4')}${chord('quarter', 'B3')}${chord('quarter', 'A3')}`,
    `${chord('half', 'C4')}${chord('quarter', 'B3')}`,
    `${chord('half', 'A3')}${chord('quarter', 'D3')}`,
    `${chord('half', 'G3', 1)}`,
    `<Dynamic><subtype>mf</subtype></Dynamic>${chord('quarter', 'E3')}${chord('quarter', 'G3')}${chord('quarter', 'B3')}`,
    `${chord('quarter', 'C4')}${chord('quarter', 'A3')}${chord('quarter', 'D3')}`,
    `${chord('half', 'D3')}${chord('quarter', 'F#3')}`,
    `${chord('half', 'G3')}${chord('quarter', 'B3')}`,
    `${chord('quarter', 'A3')}${chord('quarter', 'E3')}${chord('quarter', 'A3')}`,
    `${chord('half', 'G3')}${chord('quarter', 'B3')}`,
    `${chord('quarter', 'C4')}${chord('quarter', 'D3')}${chord('quarter', 'D3')}`,
    `${chord('half', 'G2', 1)}`,
  ];

  const pnoRhMeasures = [
    `${header0}${chord('eighth', 'B4')}${chord('eighth', 'D5')}${chord('eighth', 'G5')}${chord('eighth', 'D5')}${chord('eighth', 'B4')}${chord('eighth', 'D5')}`,
    `${chord('eighth', 'G4')}${chord('eighth', 'B4')}${chord('eighth', 'E5')}${chord('eighth', 'B4')}${chord('eighth', 'A4')}${chord('eighth', 'D5')}`,
    `${chord('eighth', 'B4')}${chord('eighth', 'D5')}${chord('eighth', 'G5')}${chord('eighth', 'D5')}${chord('quarter', ['F#4', 'C5'])}`,
    `${chord('quarter', ['G4', 'B4', 'D5'])}${chord('eighth', 'D5')}${chord('eighth', 'B4')}${chord('quarter', 'G4')}`,
    `${chord('eighth', 'C5')}${chord('eighth', 'E5')}${chord('eighth', 'G5')}${chord('eighth', 'E5')}${chord('quarter', ['C5', 'F#5'])}`,
    `${chord('quarter', ['C5', 'E5'])}${chord('eighth', 'G5')}${chord('eighth', 'E5')}${chord('quarter', ['B4', 'E5'])}`,
    `${chord('quarter', ['A4', 'D5'])}${chord('quarter', ['C5', 'E5'])}${chord('quarter', ['A4', 'C5', 'F#5'])}`,
    `${chord('half', ['G4', 'B4', 'D5'], 1)}`,
    `${chord('quarter', ['B4', 'E5'])}${chord('eighth', 'G5')}${chord('eighth', 'E5')}${chord('quarter', ['B4', 'D5'])}`,
    `${chord('quarter', ['C5', 'E5'])}${chord('quarter', ['A4', 'D5'])}${chord('quarter', ['F#4', 'C5'])}`,
    `${chord('eighth', 'D5')}${chord('eighth', 'F#5')}${chord('eighth', 'A5')}${chord('eighth', 'F#5')}${chord('quarter', ['A4', 'D5'])}`,
    `${chord('quarter', ['G4', 'B4', 'E5'])}${chord('quarter', ['B4', 'D5'])}${chord('quarter', ['G4', 'B4'])}`,
    `${chord('eighth', 'A4')}${chord('eighth', 'C5')}${chord('eighth', 'E5')}${chord('eighth', 'C5')}${chord('quarter', ['A4', 'E5'])}`,
    `${chord('quarter', ['G4', 'B4', 'D5'])}${chord('eighth', 'B4')}${chord('eighth', 'D5')}${chord('quarter', ['G4', 'B4'])}`,
    `${chord('quarter', ['A4', 'C5', 'E5'])}${chord('quarter', ['G4', 'B4', 'D5'])}${chord('quarter', ['F#4', 'C5', 'D5'])}`,
    `${chord('half', ['G4', 'B4', 'D5', 'G5'], 1)}`,
  ];

  const pnoLhMeasures = [
    `${header0}${chord('quarter', 'G2')}${chord('quarter', ['G3', 'B3'])}${chord('quarter', ['G3', 'B3'])}`,
    `${chord('quarter', 'E2')}${chord('quarter', ['E3', 'G3'])}${chord('quarter', 'D3')}`,
    `${chord('quarter', 'G2')}${chord('quarter', ['G3', 'B3'])}${chord('quarter', 'D3')}`,
    `${chord('quarter', 'G2')}${chord('quarter', ['B3', 'D4'])}${chord('quarter', ['G3', 'B3'])}`,
    `${chord('quarter', 'C3')}${chord('quarter', ['G3', 'C4'])}${chord('quarter', ['A3', 'D4'])}`,
    `${chord('quarter', 'C3')}${chord('quarter', ['G3', 'C4'])}${chord('quarter', ['E3', 'B3'])}`,
    `${chord('quarter', 'D3')}${chord('quarter', ['F#3', 'C4'])}${chord('quarter', 'D3')}`,
    `${chord('half', ['G2', 'D3', 'G3'], 1)}`,
    `${chord('quarter', 'E2')}${chord('quarter', ['G3', 'B3'])}${chord('quarter', ['G3', 'B3'])}`,
    `${chord('quarter', 'C3')}${chord('quarter', 'D3')}${chord('quarter', ['D3', 'A3'])}`,
    `${chord('quarter', 'D3')}${chord('quarter', ['A3', 'D4'])}${chord('quarter', ['F#3', 'A3'])}`,
    `${chord('quarter', 'E3')}${chord('quarter', ['G3', 'B3'])}${chord('quarter', ['G3', 'B3'])}`,
    `${chord('quarter', 'A2')}${chord('quarter', ['E3', 'A3'])}${chord('quarter', ['E3', 'A3'])}`,
    `${chord('quarter', 'G2')}${chord('quarter', ['D3', 'G3'])}${chord('quarter', ['D3', 'G3'])}`,
    `${chord('quarter', 'C3')}${chord('quarter', 'D3')}${chord('quarter', ['D2', 'D3'])}`,
    `${chord('half', ['G2', 'D3', 'G3'], 1)}`,
  ];

  const xml = `<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Spring Chamber Trio</metaTag>
    <metaTag name="subtitle">Moderato in G Major</metaTag>
    <metaTag name="composer">Studio Demo Ensemble</metaTag>
    <Part>
      <Staff id="1"><defaultClef>G</defaultClef></Staff>
      <trackName>Violin</trackName>
      <Instrument id="violin">
        <longName>Violin</longName>
        <shortName>Vln.</shortName>
        <Channel><program value="40"/><controller ctrl="7" value="100"/><controller ctrl="10" value="44"/></Channel>
      </Instrument>
    </Part>
    <Part>
      <Staff id="2"><defaultClef>F</defaultClef></Staff>
      <trackName>Violoncello</trackName>
      <Instrument id="violoncello">
        <longName>Violoncello</longName>
        <shortName>Vc.</shortName>
        <Channel><program value="42"/><controller ctrl="7" value="96"/><controller ctrl="10" value="84"/></Channel>
      </Instrument>
    </Part>
    <Part>
      <Staff id="3"><defaultClef>G</defaultClef></Staff>
      <Staff id="4"><defaultClef>F</defaultClef></Staff>
      <trackName>Piano</trackName>
      <Instrument id="piano">
        <longName>Piano</longName>
        <shortName>Pno.</shortName>
        <Channel><program value="0"/><controller ctrl="7" value="92"/><controller ctrl="10" value="64"/></Channel>
      </Instrument>
    </Part>
    <Staff id="1">${violinMeasures.map(m).join('')}</Staff>
    <Staff id="2">${celloMeasures.map(m).join('')}</Staff>
    <Staff id="3">${pnoRhMeasures.map(m).join('')}</Staff>
    <Staff id="4">${pnoLhMeasures.map(m).join('')}</Staff>
  </Score>
</museScore>`;
  saveMscz('chamber-trio.mscz', 'chamber-trio', xml);
}

// =========================================================================
// 2. Evening Nocturne (Solo Piano, D minor, 4/4, 86 BPM -> 96 BPM, 12 measures)
// =========================================================================
function buildNocturne() {
  const bpm1 = (86 / 60).toFixed(4);
  const bpm2 = (96 / 60).toFixed(4);
  const header0 = `<KeySig><concertKey>-1</concertKey></KeySig><TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>`;

  const rh = [
    `${header0}<Tempo><tempo>${bpm1}</tempo></Tempo><Dynamic><subtype>p</subtype></Dynamic>${chord('half', 'A4')}${chord('quarter', 'F5', 1)}${chord('eighth', 'E5')}`,
    `${chord('quarter', 'D5')}${chord('eighth', 'C#5')}${chord('eighth', 'D5')}${chord('half', 'A4')}`,
    `${chord('quarter', 'Bb4')}${chord('eighth', 'D5')}${chord('eighth', 'G5')}${chord('half', noteXml('F5', 'start'))}`,
    `${chord('quarter', noteXml('F5', 'stop'))}${chord('quarter', 'E5')}${chord('half', 'C#5')}`,
    `<Tempo><tempo>${bpm2}</tempo></Tempo><Dynamic><subtype>mf</subtype></Dynamic>${chord('quarter', 'D5')}${chord('eighth', 'E5')}${chord('eighth', 'F5')}${chord('quarter', 'A5')}${chord('quarter', 'G5')}`,
    `${chord('quarter', 'F5', 1)}${chord('eighth', 'E5')}${chord('half', 'D5')}`,
    `${chord('quarter', 'G5')}${chord('eighth', 'A5')}${chord('eighth', 'Bb5')}${chord('quarter', 'A5')}${chord('quarter', 'G5')}`,
    `${chord('half', 'F5')}${chord('quarter', 'E5')}${chord('quarter', 'C#5')}`,
    `<Dynamic><subtype>mp</subtype></Dynamic>${chord('quarter', 'D5')}${chord('eighth', 'C5')}${chord('eighth', 'Bb4')}${chord('quarter', 'A4')}${chord('quarter', 'F4')}`,
    `${chord('quarter', 'G4')}${chord('quarter', 'A4')}${chord('half', 'Bb4')}`,
    `<Dynamic><subtype>p</subtype></Dynamic>${chord('quarter', 'A4')}${chord('quarter', 'F4')}${chord('quarter', 'E4')}${chord('quarter', 'C#5')}`,
    `${chord('whole', ['F4', 'A4', 'D5'])}`,
  ];

  const lh = [
    `${header0}${chord('eighth', 'D3')}${chord('eighth', 'A3')}${chord('eighth', 'D4')}${chord('eighth', 'A3')}${chord('eighth', 'F3')}${chord('eighth', 'A3')}${chord('eighth', 'D4')}${chord('eighth', 'A3')}`,
    `${chord('eighth', 'D3')}${chord('eighth', 'A3')}${chord('eighth', 'D4')}${chord('eighth', 'A3')}${chord('eighth', 'C#3')}${chord('eighth', 'A3')}${chord('eighth', 'D4')}${chord('eighth', 'A3')}`,
    `${chord('eighth', 'G2')}${chord('eighth', 'D3')}${chord('eighth', 'G3')}${chord('eighth', 'D3')}${chord('eighth', 'Bb2')}${chord('eighth', 'F3')}${chord('eighth', 'D4')}${chord('eighth', 'F3')}`,
    `${chord('eighth', 'A2')}${chord('eighth', 'E3')}${chord('eighth', 'A3')}${chord('eighth', 'E3')}${chord('eighth', 'A2')}${chord('eighth', 'E3')}${chord('eighth', 'G3')}${chord('eighth', 'E3')}`,
    `${chord('eighth', 'D3')}${chord('eighth', 'A3')}${chord('eighth', 'F4')}${chord('eighth', 'A3')}${chord('eighth', 'C3')}${chord('eighth', 'G3')}${chord('eighth', 'E4')}${chord('eighth', 'G3')}`,
    `${chord('eighth', 'Bb2')}${chord('eighth', 'F3')}${chord('eighth', 'D4')}${chord('eighth', 'F3')}${chord('eighth', 'A2')}${chord('eighth', 'F3')}${chord('eighth', 'D4')}${chord('eighth', 'F3')}`,
    `${chord('eighth', 'G2')}${chord('eighth', 'D3')}${chord('eighth', 'Bb3')}${chord('eighth', 'D3')}${chord('eighth', 'A2')}${chord('eighth', 'E3')}${chord('eighth', 'C#4')}${chord('eighth', 'E3')}`,
    `${chord('eighth', 'D3')}${chord('eighth', 'A3')}${chord('eighth', 'D4')}${chord('eighth', 'A3')}${chord('eighth', 'A2')}${chord('eighth', 'E3')}${chord('eighth', 'G3')}${chord('eighth', 'E3')}`,
    `${chord('quarter', 'Bb2')}${chord('quarter', ['F3', 'D4'])}${chord('quarter', 'A2')}${chord('quarter', ['F3', 'D4'])}`,
    `${chord('quarter', 'G2')}${chord('quarter', ['D3', 'Bb3'])}${chord('quarter', 'G2')}${chord('quarter', ['D3', 'G3'])}`,
    `${chord('quarter', 'A2')}${chord('quarter', ['F3', 'A3'])}${chord('quarter', 'A2')}${chord('quarter', ['E3', 'G3'])}`,
    `${chord('whole', ['D2', 'A2', 'D3'])}`,
  ];

  const xml = `<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Evening Nocturne</metaTag>
    <metaTag name="subtitle">Andante espressivo in D Minor</metaTag>
    <metaTag name="composer">Solo Piano Study</metaTag>
    <Part>
      <Staff id="1"><defaultClef>G</defaultClef></Staff>
      <Staff id="2"><defaultClef>F</defaultClef></Staff>
      <trackName>Grand Piano</trackName>
      <Instrument id="piano">
        <longName>Grand Piano</longName>
        <shortName>Pno.</shortName>
        <Channel><program value="0"/><controller ctrl="7" value="106"/><controller ctrl="10" value="64"/></Channel>
      </Instrument>
    </Part>
    <Staff id="1">${rh.map(m).join('')}</Staff>
    <Staff id="2">${lh.map(m).join('')}</Staff>
  </Score>
</museScore>`;
  saveMscz('nocturne-piano.mscz', 'nocturne-piano', xml);
}

// =========================================================================
// 3. Midnight Brass Groove (Trumpet + Alto Sax + Acoustic Bass + Drums, C major, 4/4, 124 BPM, 12 measures)
// =========================================================================
function buildBrassGroove() {
  const bpm = (124 / 60).toFixed(4);
  const header0 = `<KeySig><concertKey>0</concertKey></KeySig><TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>`;

  const trumpet = [
    `${header0}<Tempo><tempo>${bpm}</tempo></Tempo><Dynamic><subtype>f</subtype></Dynamic>${chord('quarter', 'G5')}${rest('eighth')}${chord('eighth', 'G5')}${chord('quarter', 'E5')}${chord('quarter', 'C5')}`,
    `${chord('half', 'D5')}${rest('quarter')}${chord('eighth', 'E5')}${chord('eighth', 'G5')}`,
    `${chord('quarter', 'A5')}${chord('quarter', 'G5')}${chord('quarter', 'E5')}${chord('quarter', 'C5')}`,
    `${chord('half', 'D5')}${chord('half', 'G4')}`,
    `${chord('quarter', 'E5')}${chord('eighth', 'F5')}${chord('eighth', 'G5')}${chord('quarter', 'A5')}${chord('quarter', 'G5')}`,
    `${chord('half', 'F5')}${chord('quarter', 'D5')}${rest('quarter')}`,
    `${chord('quarter', 'G5')}${chord('eighth', 'F5')}${chord('eighth', 'E5')}${chord('quarter', 'D5')}${chord('quarter', 'C5')}`,
    `${chord('half', 'B4')}${chord('half', 'G4')}`,
    `${chord('quarter', 'C5')}${chord('eighth', 'E5')}${chord('eighth', 'G5')}${chord('quarter', 'C6')}${chord('quarter', 'A5')}`,
    `${chord('quarter', 'G5')}${chord('quarter', 'E5')}${chord('quarter', 'D5')}${chord('quarter', 'G5')}`,
    `${chord('quarter', 'E5')}${chord('quarter', 'F5')}${chord('quarter', 'G5')}${chord('quarter', 'D5')}`,
    `${chord('whole', 'C5')}`,
  ];

  const sax = [
    `${header0}<Dynamic><subtype>mf</subtype></Dynamic>${chord('quarter', 'E4')}${chord('quarter', 'G4')}${chord('quarter', 'C5')}${chord('quarter', 'E4')}`,
    `${chord('quarter', 'F4')}${chord('quarter', 'A4')}${chord('quarter', 'G4')}${chord('quarter', 'B4')}`,
    `${chord('quarter', 'E4')}${chord('quarter', 'G4')}${chord('quarter', 'A4')}${chord('quarter', 'G4')}`,
    `${chord('half', 'G4')}${chord('half', 'F4')}`,
    `${chord('quarter', 'C5')}${chord('quarter', 'A4')}${chord('quarter', 'F4')}${chord('quarter', 'A4')}`,
    `${chord('quarter', 'D5')}${chord('quarter', 'A4')}${chord('quarter', 'B4')}${chord('quarter', 'G4')}`,
    `${chord('quarter', 'C5')}${chord('quarter', 'G4')}${chord('quarter', 'A4')}${chord('quarter', 'F4')}`,
    `${chord('half', 'G4')}${chord('half', 'D4')}`,
    `${chord('quarter', 'E4')}${chord('quarter', 'G4')}${chord('quarter', 'E5')}${chord('quarter', 'C5')}`,
    `${chord('quarter', 'C5')}${chord('quarter', 'G4')}${chord('quarter', 'B4')}${chord('quarter', 'G4')}`,
    `${chord('quarter', 'C5')}${chord('quarter', 'A4')}${chord('quarter', 'B4')}${chord('quarter', 'G4')}`,
    `${chord('whole', 'E4')}`,
  ];

  const bass = [
    `${header0}${chord('quarter', 'C3')}${chord('quarter', 'E3')}${chord('quarter', 'G3')}${chord('quarter', 'A3')}`,
    `${chord('quarter', 'G2')}${chord('quarter', 'B2')}${chord('quarter', 'D3')}${chord('quarter', 'G3')}`,
    `${chord('quarter', 'A2')}${chord('quarter', 'C3')}${chord('quarter', 'E3')}${chord('quarter', 'A3')}`,
    `${chord('quarter', 'G2')}${chord('quarter', 'D3')}${chord('quarter', 'F3')}${chord('quarter', 'D3')}`,
    `${chord('quarter', 'F2')}${chord('quarter', 'A2')}${chord('quarter', 'C3')}${chord('quarter', 'F3')}`,
    `${chord('quarter', 'D3')}${chord('quarter', 'A2')}${chord('quarter', 'G2')}${chord('quarter', 'B2')}`,
    `${chord('quarter', 'C3')}${chord('quarter', 'E3')}${chord('quarter', 'F3')}${chord('quarter', 'D3')}`,
    `${chord('quarter', 'G2')}${chord('quarter', 'B2')}${chord('quarter', 'D3')}${chord('quarter', 'F#3')}`,
    `${chord('quarter', 'C3')}${chord('quarter', 'G3')}${chord('quarter', 'E3')}${chord('quarter', 'A2')}`,
    `${chord('quarter', 'F2')}${chord('quarter', 'C3')}${chord('quarter', 'G2')}${chord('quarter', 'D3')}`,
    `${chord('quarter', 'A2')}${chord('quarter', 'F2')}${chord('quarter', 'G2')}${chord('quarter', 'B2')}`,
    `${chord('whole', 'C2')}`,
  ];

  const drumBar = `${chord('eighth', [36, 42])}${chord('eighth', [42])}${chord('eighth', [38, 42])}${chord('eighth', [42])}${chord('eighth', [36, 42])}${chord('eighth', [36, 42])}${chord('eighth', [38, 42])}${chord('eighth', [42])}`;
  const drumFinal = `${chord('whole', [36, 49])}`;
  const drums = Array.from({ length: 12 }, (_, i) => {
    const p = i === 0 ? `<TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>` : '';
    return `${p}${i === 11 ? drumFinal : drumBar}`;
  });

  const xml = `<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Midnight Brass Groove</metaTag>
    <metaTag name="subtitle">Upbeat Quartet with Drums</metaTag>
    <metaTag name="composer">Studio Demo Quartet</metaTag>
    <Part>
      <Staff id="1"><defaultClef>G</defaultClef></Staff>
      <trackName>Trumpet</trackName>
      <Instrument id="bb-trumpet">
        <longName>Trumpet</longName>
        <shortName>Tpt.</shortName>
        <Channel><program value="56"/><controller ctrl="7" value="96"/><controller ctrl="10" value="48"/></Channel>
      </Instrument>
    </Part>
    <Part>
      <Staff id="2"><defaultClef>G</defaultClef></Staff>
      <trackName>Alto Sax</trackName>
      <Instrument id="alto-saxophone">
        <longName>Alto Sax</longName>
        <shortName>A.Sax</shortName>
        <Channel><program value="65"/><controller ctrl="7" value="94"/><controller ctrl="10" value="80"/></Channel>
      </Instrument>
    </Part>
    <Part>
      <Staff id="3"><defaultClef>F</defaultClef></Staff>
      <trackName>Acoustic Bass</trackName>
      <Instrument id="acoustic-bass">
        <longName>Acoustic Bass</longName>
        <shortName>Bass</shortName>
        <Channel><program value="32"/><controller ctrl="7" value="108"/><controller ctrl="10" value="64"/></Channel>
      </Instrument>
    </Part>
    <Part>
      <Staff id="4"><defaultClef>PERC</defaultClef></Staff>
      <trackName>Drumset</trackName>
      <Instrument id="drumset">
        <longName>Drumset</longName>
        <shortName>Dr.</shortName>
        <useDrumset>1</useDrumset>
        <Channel><controller ctrl="7" value="90"/><controller ctrl="10" value="64"/></Channel>
      </Instrument>
    </Part>
    <Staff id="1">${trumpet.map(m).join('')}</Staff>
    <Staff id="2">${sax.map(m).join('')}</Staff>
    <Staff id="3">${bass.map(m).join('')}</Staff>
    <Staff id="4">${drums.map(m).join('')}</Staff>
  </Score>
</museScore>`;
  saveMscz('brass-groove.mscz', 'brass-groove', xml);
}

// =========================================================================
// 4. Violin & Cello Elegy (Expressive Duo, D minor, 4/4, 76 -> 84 -> 72 BPM, 16 measures)
// =========================================================================
function buildStringsDuo() {
  const header0 = `<KeySig><concertKey>-1</concertKey></KeySig><TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>`;

  const violinMeasures = [
    // m.1-2: Rest so solo Cello opens unmasked
    `${header0}${tempo(76)}${rest('whole')}`,
    `${rest('whole')}`,
    // m.3-4: Violin enters pp -> cresc -> mf -> dim phrase breath
    `${dyn('pp')}${hairpinStart(true)}${slurStart()}${chord('half', 'A4', 0, ['articTenutoBelow'])}${chord('quarter', 'D5')}${chord('quarter', 'F5')}`,
    `${hairpinEnd()}${dyn('mf')}${hairpinStart(false)}${slurEnd()}${chord('half', 'E5', 1)}${hairpinEnd()}${dyn('p')}${rest('quarter')}`,
    // m.5-6: Lyrical dialogue & 2-measure mp -> f crescendo
    `${dyn('mp')}${hairpinStart(true)}${slurStart()}${chord('quarter', 'F5')}${chord('eighth', 'G5')}${chord('eighth', 'A5')}${chord('half', 'G5')}`,
    `${chord('quarter', 'F5')}${chord('quarter', 'E5')}${chord('quarter', 'D5')}${slurEnd()}${chord('quarter', 'E5')}${hairpinEnd()}`,
    // m.7-8: Climax sfz A5 + dramatic fp crescendo swell whole note
    `${tempo(84)}${dyn('sfz')}${chord('half', 'A5', 0, ['articAccentAbove'])}${dyn('f')}${slurStart()}${chord('quarter', 'G5')}${slurEnd()}${chord('quarter', 'F5')}`,
    `${dyn('fp')}${hairpinStart(true)}${chord('whole', 'E5')}${hairpinEnd()}`,
    // m.9-10: Crisp spiccato/staccato/marcato/accent interplay
    `${dyn('f')}${chord('quarter', 'D5', 0, ['articMarcatoAbove'])}${chord('eighth', 'F5', 0, ['articStaccatoAbove'])}${chord('eighth', 'E5', 0, ['articStaccatoAbove'])}${chord('quarter', 'D5', 0, ['articStaccatoAbove'])}${chord('quarter', 'C#5', 0, ['articAccentAbove'])}`,
    `${chord('quarter', 'D5', 0, ['articStaccatoAbove'])}${chord('quarter', 'A4', 0, ['articStaccatoAbove'])}${chord('quarter', 'Bb4', 0, ['articAccentAbove'])}${chord('quarter', 'A4', 0, ['articTenutoBelow'])}`,
    // m.11-12: Broad slurred legato descent f -> dim -> mp + breath
    `${dyn('f')}${hairpinStart(false)}${slurStart()}${chord('half', 'A5')}${chord('quarter', 'G5')}${chord('quarter', 'F5')}`,
    `${chord('half', 'E5')}${slurEnd()}${chord('quarter', 'D5')}${hairpinEnd()}${dyn('mp')}${rest('quarter')}`,
    // m.13-14: Tender recapitulation (72 BPM, p)
    `${tempo(72)}${dyn('p')}${slurStart()}${chord('half', 'F4', 0, ['articTenutoBelow'])}${chord('quarter', 'A4')}${chord('quarter', 'D5')}`,
    `${hairpinStart(false)}${chord('half', 'E5')}${chord('quarter', 'D5')}${slurEnd()}${chord('quarter', 'C#5')}${hairpinEnd()}`,
    // m.15-16: 2-measure tied whole note morendo ending
    `${dyn('pp')}${hairpinStart(false)}${chord('whole', noteXml('D5', 'start'))}`,
    `${chord('whole', noteXml('D5', 'stop'))}${hairpinEnd()}`,
  ];

  const celloMeasures = [
    // m.1-2: Solo Cello opens warmly in D minor with tenuto, slur, dim. & breath
    `${header0}${dyn('p')}${slurStart()}${chord('half', 'D3', 0, ['articTenutoBelow'])}${chord('quarter', 'F3')}${chord('quarter', 'A3')}`,
    `${hairpinStart(false)}${chord('half', 'G3')}${chord('quarter', 'F3')}${slurEnd()}${chord('quarter', 'E3')}${hairpinEnd()}`,
    // m.3-4: Soft pedal under Violin entry + mutual phrase-end rest
    `${dyn('pp')}${chord('whole', 'D3')}`,
    `${chord('half', 'A2', 1)}${rest('quarter')}`,
    // m.5-6: Warm ascending crescendo counter-melody
    `${dyn('mp')}${hairpinStart(true)}${slurStart()}${chord('half', 'Bb2')}${chord('half', 'C3')}`,
    `${chord('half', 'D3')}${slurEnd()}${chord('half', 'A2')}${hairpinEnd()}`,
    // m.7-8: High singing D4 tenor cello climax + fp crescendo whole note
    `${dyn('f')}${slurStart()}${chord('half', 'D4', 0, ['articTenutoAbove'])}${chord('quarter', 'Bb3')}${slurEnd()}${chord('quarter', 'G3')}`,
    `${dyn('fp')}${hairpinStart(true)}${chord('whole', 'A2')}${hairpinEnd()}`,
    // m.9-10: Marcato / staccato / accent rhythmic interplay
    `${dyn('f')}${chord('quarter', 'D3', 0, ['articMarcatoBelow'])}${chord('quarter', 'A2', 0, ['articStaccatoBelow'])}${chord('quarter', 'Bb2', 0, ['articStaccatoBelow'])}${chord('quarter', 'A2', 0, ['articAccentBelow'])}`,
    `${chord('eighth', 'D3', 0, ['articStaccatoBelow'])}${chord('eighth', 'F3', 0, ['articStaccatoBelow'])}${chord('quarter', 'G3', 0, ['articStaccatoBelow'])}${chord('quarter', 'G2', 0, ['articAccentBelow'])}${chord('quarter', 'A2', 0, ['articTenutoBelow'])}`,
    // m.11-12: Slurred descent f -> dim -> mp + quarter rest breath
    `${dyn('f')}${hairpinStart(false)}${slurStart()}${chord('half', 'D3')}${chord('quarter', 'Bb2')}${chord('quarter', 'G2')}`,
    `${chord('half', 'A2')}${slurEnd()}${chord('quarter', 'A2')}${hairpinEnd()}${dyn('mp')}${rest('quarter')}`,
    // m.13-14: Tender return (p)
    `${dyn('p')}${slurStart()}${chord('half', 'Bb2', 0, ['articTenutoBelow'])}${chord('quarter', 'F3')}${chord('quarter', 'D3')}`,
    `${hairpinStart(false)}${chord('half', 'A2')}${slurEnd()}${chord('half', 'A2')}${hairpinEnd()}`,
    // m.15-16: 2-measure tied whole note morendo ending
    `${dyn('pp')}${hairpinStart(false)}${chord('whole', noteXml('D3', 'start'))}`,
    `${chord('whole', noteXml('D3', 'stop'))}${hairpinEnd()}`,
  ];

  const xml = `<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.00">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Violin &amp; Cello Elegy</metaTag>
    <metaTag name="subtitle">Andante espressivo in D Minor</metaTag>
    <metaTag name="composer">Strings Showcase</metaTag>
    <Part>
      <Staff id="1"><defaultClef>G</defaultClef></Staff>
      <trackName>Violin</trackName>
      <Instrument id="violin">
        <longName>Violin</longName>
        <shortName>Vln.</shortName>
        <Channel><program value="40"/><controller ctrl="7" value="104"/><controller ctrl="10" value="38"/></Channel>
      </Instrument>
    </Part>
    <Part>
      <Staff id="2"><defaultClef>F</defaultClef></Staff>
      <trackName>Violoncello</trackName>
      <Instrument id="violoncello">
        <longName>Violoncello</longName>
        <shortName>Vc.</shortName>
        <Channel><program value="42"/><controller ctrl="7" value="110"/><controller ctrl="10" value="90"/></Channel>
      </Instrument>
    </Part>
    <Staff id="1">${violinMeasures.map(m).join('')}</Staff>
    <Staff id="2">${celloMeasures.map(m).join('')}</Staff>
  </Score>
</museScore>`;
  saveMscz('strings-duo.mscz', 'strings-duo', xml);
}

buildChamberTrio();
buildNocturne();
buildBrassGroove();
buildStringsDuo();
