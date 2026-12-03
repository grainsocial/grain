<script lang="ts">
	import AppPage from '#lib/AppPage.svelte';

	let { data, form } = $props();

	// Its form posted and refused: the screen again, the handle as typed and why.
	const screen = $derived(
		form
			? {
					...data.screen,
					signIn: { ...data.screen.signIn!, handle: form.handle, error: form.error }
				}
			: data.screen
	);
</script>

<AppPage {screen} {data} />
