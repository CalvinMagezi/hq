import { useCallback, useEffect, useState } from 'react'
import { useShallow } from 'zustand/react/shallow'
import { useHQStore } from '~/store/hqStore'
import { fetchFoldersClient, fetchInitiativesClient, fetchSpacesClient, fetchTasksClient } from '~/lib/tasksApi'
import { useWS } from '~/context/WebSocketContext'
import { useCatchUp } from '~/lib/useRefreshOn'

/** The tasks page's store slice, plus loaders that refresh it from the server. */
export function useTasksData() {
  const store = useHQStore(
    useShallow((s) => ({
      tasks: s.tasks,
      setTasks: s.setTasks,
      upsertTask: s.upsertTask,
      removeTask: s.removeTask,
      spaces: s.spaces,
      setSpaces: s.setSpaces,
      folders: s.folders,
      setFolders: s.setFolders,
      initiatives: s.initiatives,
      setInitiatives: s.setInitiatives,
      selectedTaskId: s.selectedTaskId,
      setSelectedTaskId: s.setSelectedTaskId,
    })),
  )
  const { setTasks, setSpaces, setFolders, setInitiatives } = store
  // True from the first draw: nothing has been asked yet, so an empty list means nothing.
  const [isRefreshing, setIsRefreshing] = useState(true)
  const [loadFailed, setLoadFailed] = useState(false)
  const { subscribe } = useWS()

  const loadTaxonomy = useCallback(async () => {
    try {
      const [spacesRes, foldersRes, initiativesRes] = await Promise.all([
        fetchSpacesClient(),
        fetchFoldersClient(),
        fetchInitiativesClient(),
      ])
      setSpaces(spacesRes.spaces)
      setFolders(foldersRes.folders)
      setInitiatives(initiativesRes.initiatives)
    } catch (e) {
      console.error('Failed to load spaces/folders/initiatives:', e)
    }
  }, [setSpaces, setFolders, setInitiatives])

  // Archived lists and tasks stay in the store so search, the Active badge, dependents and
  // dependency arrows still see them; the visible lists filter them out with withoutShelved.
  const loadInitiatives = useCallback(async () => {
    try {
      setInitiatives((await fetchInitiativesClient()).initiatives)
    } catch (e) {
      console.error('Failed to load lists:', e)
    }
  }, [setInitiatives])

  const loadTasks = useCallback(async () => {
    setIsRefreshing(true)
    try {
      const res = await fetchTasksClient()
      setTasks(res.tasks)
      setLoadFailed(false)
    } catch (e) {
      console.error('Failed to load tasks:', e)
      setLoadFailed(true)
    } finally {
      setIsRefreshing(false)
    }
  }, [setTasks])

  useEffect(() => {
    loadTaxonomy()
    loadTasks()
  }, [loadTaxonomy, loadTasks])

  // Changes made while the link was down sent their events to nobody.
  useCatchUp(() => {
    void loadTaxonomy()
    void loadTasks()
  })

  // Fallback for task mutations that didn't originate in this browser tab
  // (agent tool calls via MCP): tasks_watch.rs polls the DB and broadcasts
  // task:sync; the event carries no per-task delta, so a change refetches all.
  // Lists come too, since archiving one changes no task row.
  useEffect(() => {
    return subscribe((msg) => {
      if (msg.type !== 'task:sync') return
      loadTasks()
      loadInitiatives()
    })
  }, [subscribe, loadTasks, loadInitiatives])

  return { ...store, isRefreshing, loadFailed, loadTaxonomy, loadTasks }
}
