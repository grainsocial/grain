// Last, once every flow has run, passed or not: what every screen asked of
// grain-serve and HUD was answered, rather than failed or refused as a
// method it does not serve.

import { expect } from '@playwright/test';
import { failures, test } from './pages.mjs';

test('every call the screens made was answered', async () => {
	expect(failures()).toEqual([]);
});
