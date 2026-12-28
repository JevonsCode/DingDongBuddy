package com.dingdongbuddy.companion

import java.io.File

/** Android 8–9 equivalent of the unique name assigned by MediaStore. */
internal fun savePrivateDownload(source: File, directory: File, name: String): File {
    require(name.isNotBlank() && name != "." && name != ".." && File(name).name == name)
    val split = name.lastIndexOf('.').takeIf { it > 0 } ?: name.length
    val stem = name.substring(0, split)
    val extension = name.substring(split)
    for (index in 0..999) {
        val candidate = if (index == 0) name else "$stem ($index)$extension"
        val target = File(directory, candidate)
        if (!target.createNewFile()) continue
        try {
            target.outputStream().use { output -> source.inputStream().use { it.copyTo(output) } }
            return target
        } catch (error: Exception) {
            target.delete()
            throw error
        }
    }
    error("No unique download name available")
}
