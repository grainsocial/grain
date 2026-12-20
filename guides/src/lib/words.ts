import en from '../../../web/words/grain.social/en.json';

type Word = string | { text?: string; other?: string };
const words = en as unknown as Record<string, Word>;

/** A word as Grain says it, by its key in web/words/grain.social/en.json. */
export function appWord(key: string) {
	const word = words[key];
	const text = typeof word === 'string' ? word : (word?.text ?? word?.other);
	if (!text) throw new Error(`web/words/grain.social/en.json has no word ${key}`);
	return text;
}
