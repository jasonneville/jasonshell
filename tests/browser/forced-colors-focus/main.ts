import { mount } from 'svelte';
import '../../../src/app.css';
// @ts-ignore plain-JS fixture component: a lang=ts file beside its own vite.config.ts breaks svelte-check
import Harness from './Harness.svelte';

const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';
mount(Harness, { target: document.querySelector('#surface')!, props: { dialog: params.get('dialog') === '1' } });
document.documentElement.dataset.ready = 'true';
