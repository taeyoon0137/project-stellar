// The icon in the tab follows the system, also in a tab that is already open.
// The build draws both icons from icon.svg, which stays in the link for pages without scripts.
{
  const icon = document.querySelector('link[rel="icon"][type="image/svg+xml"]')
  const dark = matchMedia('(prefers-color-scheme: dark)')
  const follow = () => { icon.href = dark.matches ? '/icon-dark.svg' : '/icon-light.svg' }
  dark.addEventListener('change', follow)
  follow()
}
