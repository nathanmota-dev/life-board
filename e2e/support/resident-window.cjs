const { join } = require("node:path")
const electron = require("electron")
const { app } = electron

const root = process.env.LIFE_BOARD_E2E_ROOT
app.setAppPath(root)
require("./clock.cjs")()
electron.dialog.showErrorBox = (title, message) => {
  console.error(`${title}: ${message}`)
  app.exit(1)
}

require(join(root, "out/main/index.js"))
