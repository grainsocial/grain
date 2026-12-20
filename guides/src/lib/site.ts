/** The topics a guide can be in, in their order, and what each is called. */
export const TOPICS = {
	sharing: 'Sharing photos',
	finding: 'Finding photos',
	people: 'People and groups',
	privacy: 'Privacy and your data',
	account: 'Your account'
} as const;
export type Topic = keyof typeof TOPICS;
