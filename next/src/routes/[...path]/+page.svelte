<script lang="ts">
	import AppPage from '#lib/AppPage.svelte';

	let { data } = $props();
</script>

<AppPage screen={data.screen} under={data.under} {data} />
