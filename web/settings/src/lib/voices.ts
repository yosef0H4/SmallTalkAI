import kokoroVoices from '../../../../assets/catalog/kokoro-voices.json';
import { languageName, t, tEnglish } from './i18n';
import { matchesSearch, normalizeSearch } from './search';
import type { ComboItem } from './types';

/** Sherpa's voices.bin sorts upstream F1..F5, then M1..M5. */
export function supertonicVoices(): (ComboItem & { search: string })[] {
  return Array.from({ length: 10 }, (_, index) => {
    const gender = index < 5 ? 'female' : 'male';
    const number = index % 5 + 1;
    const id = `${gender === 'female' ? 'F' : 'M'}${number}`;
    const tone = `voice.${id.toLowerCase()}`;
    return {
      value: `sid:${index}`,
      label: t(`voice.${gender}`, { number }),
      meta: t(tone),
      search: `${id} ${index} ${tEnglish(`voice.${gender}`, { number })} ${tEnglish(tone)}`,
    };
  });
}

/** Gender words are facets: "male" must not also match "female". */
export function matchesSupertonicVoice(query: string, item: ComboItem & { search?: string }): boolean {
  const index = Number(item.value.replace(/^sid:/, ''));
  const terms = normalizeSearch(query)
    .replace(/[٠-٩۰-۹]/g, digit => String(digit.charCodeAt(0) - (digit <= '٩' ? 0x0660 : 0x06f0)))
    .replace(/(female|male|نسائي|رجالي)(?=\d)/g, '$1 ')
    .trim().split(/\s+/).filter(Boolean);
  const male = terms.some(term => term === 'male' || term === 'رجالي');
  const female = terms.some(term => term === 'female' || term === 'نسائي');
  if ((male && (index < 5 || female)) || (female && index >= 5)) return false;
  // With a gender, the number is its visible ordinal. Unqualified numbers keep
  // matching the legacy zero-based speaker IDs.
  if ((male || female) && terms.some(term => /^\d+$/.test(term) && Number(term) !== index % 5 + 1)) return false;
  const remaining = terms.filter(term => !['male', 'female', 'رجالي', 'نسائي'].includes(term));
  return matchesSearch(remaining.join(' '), item.label, item.meta, item.value, item.search);
}
/** Kokoro's voices speak one language each, so a known language leaves only its own. */
export function localVoiceOptions(model: string | null, language: string): ComboItem[] {
  if (model === "supertonic3") return supertonicVoices();
  return kokoroVoices.filter(voice => !language || voice.language === language)
    .map(({ id, language }) => ({ value: id, label: id, meta: languageName(language) }));
}

/** The voice that reads `language`: the chosen one if it can, otherwise the default. */
export function localVoice(model: string | null, chosen: string | null | undefined, language: string): string {
  if (model === "supertonic3") return chosen || "sid:0";
  const speaks = kokoroVoices.filter(voice => !language || voice.language === language);
  return (speaks.find(voice => voice.id === chosen) ?? speaks[0] ?? kokoroVoices[0]).id;
}

export const voiceLanguage = (voice: string) => kokoroVoices.find(entry => entry.id === voice)?.language;

/** What a voice says when it is tested, in the languages Kokoro speaks. */
export const voiceSamples: Record<string, string> = {
  es: "Así suena esta voz en SmallTalkAI.",
  fr: "Voici comment cette voix sonne dans SmallTalkAI.",
  it: "Ecco come suona questa voce in SmallTalkAI.",
  pt: "É assim que esta voz soa no SmallTalkAI.",
  hi: "SmallTalkAI में यह आवाज़ ऐसी सुनाई देती है।",
  zh: "这就是这个声音在 SmallTalkAI 中的效果。",
};
